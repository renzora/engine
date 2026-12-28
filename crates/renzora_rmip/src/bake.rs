//! Encoder for `.rmip` files.
//!
//! Decodes arbitrary image bytes (PNG/JPG/WebP/etc), optionally clamps the
//! resolution, generates a full mipmap chain via Lanczos3 downsampling, and
//! GPU-block-compresses each level (BC1/BC3/BC5/BC7) before writing the
//! binary container described in the crate root. Used by `renzora_import` at
//! import time. Gated behind the `bake` feature so consumers that only load
//! `.rmip` (the editor + runtime) don't pull in `image`/`intel_tex_2`.
//!
//! The format-selection logic mirrors Godot's texture importer: sRGB color →
//! BC7 (or BC1/BC3 in the non-"high quality" path), tangent-space normals →
//! BC5 with renormalized mips, linear multi-channel data → BC7/BC1.

use image::{imageops::FilterType, GenericImageView, ImageBuffer, Rgba};
#[cfg(not(target_arch = "wasm32"))]
use intel_tex_2 as intel_tex;

use crate::{mip_count, RmipFormat, HEADER_LEN, MAGIC, VERSION};

/// `std::_Xlength_error`, supplied so a Windows build needs no C++ runtime DLL.
///
/// `intel_tex_2` does not compile its ISPC kernels: it ships them prebuilt as
/// `.lib` files checked into the crate, and those were built by its author
/// against the DYNAMIC CRT. Their objects carry `/DEFAULTLIB:msvcprt`, so the
/// linker loads the import library for `msvcp140.dll` no matter what the rest of
/// the build asked for. The engine static-links the CRT precisely so that
/// nothing has to ship beside it (see `.cargo/config.toml`), and this one
/// third-party archive was undoing that on its own: it is why `renzora_editor.dll`
/// alone still imported `msvcp140.dll` after the switch, while every other
/// binary came out clean.
///
/// `.cargo/config.toml` answers the directive with `/NODEFAULTLIB:msvcprt.lib`,
/// which leaves exactly one symbol unresolved. This is it, and it is the whole
/// of the C++ standard library those archives touch: MSVC's containers call it
/// when a `reserve`/`resize` exceeds `max_size`, and it normally throws
/// `std::length_error`. There is no C++ runtime here to throw with, and it is
/// unreachable from anything this crate calls (buffers sized from an image that
/// already fits in memory), so aborting is the
/// honest translation rather than a silent lie about unwinding.
///
/// Mixing in the STATIC C++ runtime instead does not work, and the linker says
/// so rather than miscompiling: `libcpmt.lib` declares `RuntimeLibrary` as
/// `MT_StaticRelease` against the prebuilt object's `MD_DynamicRelease`, which
/// `/failifmismatch` rejects outright.
#[cfg(all(windows, target_env = "msvc", not(target_arch = "wasm32")))]
#[export_name = "?_Xlength_error@std@@YAXPEBD@Z"]
pub extern "C" fn xlength_error(_what: *const core::ffi::c_char) -> ! {
    std::process::abort()
}

// Two functions of the DLL C runtime, as the same prebuilt archives import them.
//
// Same cause as [`xlength_error`]: `ispc_texcomp_astc`, the ASTC half of
// `intel_tex_2`'s prebuilt objects, was compiled against the dynamic CRT, so
// its `assert`s and the MSVC STL's bounds checks call `_wassert` and
// `_invalid_parameter_noinfo_noreturn` through the DLL's import slots,
// `__imp_` and the name. A static CRT has the functions but no slots, and the
// standalone companion (`renzora_companion_server`) failed to link on them, on
// both Windows architectures.
//
// An import slot is a pointer to the function, so each of these is a pointer to
// one that aborts. What they serve checks the encoder's own workings, not what
// it is given, so neither is expected to be reached.
//
// The same objects also tell the linker to bring in the DLL runtime itself
// (`/DEFAULTLIB:MSVCRT`, which leads to `ucrt.lib`). Beside the static one that
// either defines these slots a second time, a link error every test binary with
// this crate in it used to hit, or leaves a program with parts of both runtimes.
// The first line refuses it, as `.cargo/config.toml` does for `msvcprt`. It is
// here and not there because the flag belongs to these objects, and only in a
// build with the static runtime, which has everything they need.
#[cfg(all(windows, target_env = "msvc", target_feature = "crt-static"))]
core::arch::global_asm!(
    ".section .drectve,\"yn\"",
    ".ascii \" /NODEFAULTLIB:msvcrt.lib /NODEFAULTLIB:ucrt.lib \"",
    ".section .rdata,\"dr\"",
    ".p2align 3",
    ".globl __imp__wassert",
    "__imp__wassert:",
    ".globl __imp__invalid_parameter_noinfo_noreturn",
    "__imp__invalid_parameter_noinfo_noreturn:",
    ".quad {abort}",
    ".text",
    abort = sym crt_abort,
);

#[cfg(all(windows, target_env = "msvc", target_feature = "crt-static"))]
unsafe extern "C" fn crt_abort() -> ! {
    std::process::abort()
}

/// Make the linker take in the object holding the above before it reaches the
/// encoder's. It looks into a library only for names something asks for.
#[cfg(not(target_arch = "wasm32"))]
fn link_crt_slots() {
    #[cfg(all(windows, target_env = "msvc", target_feature = "crt-static"))]
    {
        unsafe extern "C" {
            #[link_name = "__imp__wassert"]
            static SLOT: usize;
        }
        // SAFETY: defined above, and never written.
        core::hint::black_box(unsafe { SLOT });
    }
}

/// Semantic role of a texture. Drives the sRGB-vs-linear choice and which
/// GPU block format the data is compressed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureRole {
    /// sRGB color (base color, emissive). Keeps full RGBA.
    Color,
    /// Tangent-space normal map. Linear; stored as BC5 (R,G) with the mip
    /// chain renormalized. Bevy reconstructs Z from the two channels.
    NormalMap,
    /// Linear multi-channel data (metallic-roughness, occlusion,
    /// spec-glossiness). Keeps full RGBA, no gamma.
    LinearData,
}

impl TextureRole {
    fn is_srgb(self) -> bool {
        matches!(self, TextureRole::Color)
    }
}

/// Controls how an image is baked into a `.rmip`.
#[derive(Clone, Copy, Debug)]
pub struct BakeParams {
    /// Semantic role — see [`TextureRole`].
    pub role: TextureRole,
    /// Use GPU block compression. When `false`, stores uncompressed RGBA8
    /// (still mipmapped) — useful as an escape hatch or for tiny textures.
    pub compress: bool,
    /// Prefer BC7 (1 byte/px, best quality) over BC1/BC3 (0.5–1 byte/px,
    /// cheaper, visible block artifacts on gradients). Ignored for normal
    /// maps, which always use BC5.
    pub high_quality: bool,
    /// Clamp the longest side to at most this many texels before baking
    /// (`0` disables clamping). Downsampling at import is the biggest single
    /// win for over-authored 4K texture sets.
    pub max_size: u32,
}

impl Default for BakeParams {
    fn default() -> Self {
        Self {
            role: TextureRole::Color,
            compress: true,
            high_quality: true,
            max_size: 2048,
        }
    }
}

impl BakeParams {
    /// Pick the on-disk GPU format for this role given the source's alpha and
    /// the compression settings. Mirrors Godot's importer decision tree.
    fn select_format(&self, has_alpha: bool) -> RmipFormat {
        if !self.compress {
            return if self.role.is_srgb() {
                RmipFormat::Rgba8UnormSrgb
            } else {
                RmipFormat::Rgba8Unorm
            };
        }
        match self.role {
            TextureRole::NormalMap => RmipFormat::Bc5RgUnorm,
            TextureRole::Color => {
                if self.high_quality {
                    RmipFormat::Bc7RgbaUnormSrgb
                } else if has_alpha {
                    RmipFormat::Bc3RgbaUnormSrgb
                } else {
                    RmipFormat::Bc1RgbaUnormSrgb
                }
            }
            TextureRole::LinearData => {
                if self.high_quality {
                    RmipFormat::Bc7RgbaUnorm
                } else if has_alpha {
                    RmipFormat::Bc3RgbaUnorm
                } else {
                    RmipFormat::Bc1RgbaUnorm
                }
            }
        }
    }
}

/// Decode arbitrary image bytes (PNG/JPG/etc) and bake them into a `.rmip`
/// byte vector according to `params`.
pub fn bake_image(bytes: &[u8], params: BakeParams) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("decode image: {e}"))?;
    let (w, h) = img.dimensions();
    let rgba = img.to_rgba8();
    bake_rgba8(rgba.as_raw(), w, h, params)
}

/// Bake a `.rmip` from a pre-decoded RGBA8 buffer. `pixels.len()` must be
/// `width * height * 4`.
pub fn bake_rgba8(
    pixels: &[u8],
    width: u32,
    height: u32,
    params: BakeParams,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("zero-sized image".into());
    }
    let expected = (width as usize) * (height as usize) * 4;
    if pixels.len() != expected {
        return Err(format!(
            "pixel buffer size {} doesn't match {width}x{height}*4 = {expected}",
            pixels.len(),
        ));
    }

    let mut base: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_raw(width, height, pixels.to_vec())
            .ok_or_else(|| "ImageBuffer::from_raw failed".to_string())?;

    // Normal maps hold a vector in RGB, not colour, and keep their own resize.
    let resize = |img: &ImageBuffer<Rgba<u8>, Vec<u8>>, w: u32, h: u32| {
        if params.role == TextureRole::NormalMap {
            image::imageops::resize(img, w, h, FilterType::Lanczos3)
        } else {
            resize_rgba(img, w, h)
        }
    };

    // ── Resolution clamp ────────────────────────────────────────────────
    // Downsample the longest side to `max_size`, preserving aspect ratio.
    if params.max_size > 0 && width.max(height) > params.max_size {
        let scale = params.max_size as f32 / width.max(height) as f32;
        let new_w = ((width as f32 * scale).round() as u32).max(1);
        let new_h = ((height as f32 * scale).round() as u32).max(1);
        base = resize(&base, new_w, new_h);
    }
    let width = base.width();
    let height = base.height();

    let renormalize = params.role == TextureRole::NormalMap;
    let has_alpha = !renormalize && base.pixels().any(|p| p.0[3] != 255);
    let format = params.select_format(has_alpha);

    // ── Block alignment ─────────────────────────────────────────────────
    // GPU block-compressed formats (BC1/3/5/7) require the texture's *base*
    // dimensions to be a multiple of the 4×4 block size. wgpu rejects a
    // non-aligned base outright at upload (e.g. a 517-wide BC5 normal map →
    // "Width 517 is not a multiple of Bc5RgUnorm's block width (4)"), which
    // crashes the renderer on project load. Round the base up to the next
    // multiple of 4 *before* building the mip chain, so the stored base, every
    // halved level, and the per-level sizes wgpu derives by shifting the base
    // all stay block-consistent (`floor(x/2)` iterated equals `x >> level`, so
    // an aligned base keeps the whole chain aligned to the loader's view).
    // We resize rather than edge-pad so UV 0..1 keeps mapping to the full image.
    // Uncompressed RGBA8 has no block constraint, so leave it untouched.
    let (width, height, base) = if format.is_block_compressed() {
        let aw = width.div_ceil(4) * 4;
        let ah = height.div_ceil(4) * 4;
        if (aw, ah) != (width, height) {
            (aw, ah, resize(&base, aw, ah))
        } else {
            (width, height, base)
        }
    } else {
        (width, height, base)
    };

    // ── Mip chain (Lanczos3, renormalized for normal maps) ──────────────
    let mips = mip_count(width, height);
    let mut levels: Vec<ImageBuffer<Rgba<u8>, Vec<u8>>> = Vec::with_capacity(mips as usize);
    levels.push(base.clone());
    let mut current = base;
    for _ in 1..mips {
        let new_w = (current.width() / 2).max(1);
        let new_h = (current.height() / 2).max(1);
        let mut resized = resize(&current, new_w, new_h);
        if renormalize {
            renormalize_normals(&mut resized);
        }
        levels.push(resized.clone());
        current = resized;
    }

    // ── Encode each level to the chosen GPU format ──────────────────────
    let mut payload =
        Vec::with_capacity(format.payload_size(width, height, mips));
    for level in &levels {
        encode_level(format, level, &mut payload)?;
    }

    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&mips.to_le_bytes());
    out.extend_from_slice(&format.code().to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Resize an image whose colour is weighted by its alpha while it is averaged.
///
/// Averaging colour and alpha separately (what `imageops::resize` does) lets
/// the colour of fully clear texels into the result. Those are usually black,
/// so wherever a shrink blends opaque detail with clear gaps the colour comes
/// out far too dark: a quarter-covered hair texel, a quarter brown strand and
/// three quarters black gap, came out nearly black at a quarter opacity, and
/// a character's hair cards, imported at a quarter of their authored size,
/// drew as a dark veil that caught the sky's reflection as a pale halo round
/// her head. Premultiplied, a clear texel weighs nothing, and the result keeps
/// the strands' own colour at the coverage they really have.
///
/// Images with no alpha (every texel opaque) are resized as they are.
fn resize_rgba(img: &ImageBuffer<Rgba<u8>, Vec<u8>>, width: u32, height: u32) -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    if img.pixels().all(|p| p.0[3] == 255) {
        return image::imageops::resize(img, width, height, FilterType::Lanczos3);
    }
    // `image` keeps f32 channels in 0..1 and clamps to it.
    let premultiplied: ImageBuffer<Rgba<f32>, Vec<f32>> = ImageBuffer::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b, a] = img.get_pixel(x, y).0.map(|c| f32::from(c) / 255.0);
        Rgba([r * a, g * a, b * a, a])
    });
    let resized = image::imageops::resize(&premultiplied, width, height, FilterType::Lanczos3);
    ImageBuffer::from_fn(width, height, |x, y| {
        let [r, g, b, a] = resized.get_pixel(x, y).0;
        let alpha = a.clamp(0.0, 1.0);
        let to_u8 = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        let unpremultiply = |c: f32| if alpha > 0.0 { to_u8(c / alpha) } else { 0 };
        Rgba([unpremultiply(r), unpremultiply(g), unpremultiply(b), to_u8(alpha)])
    })
}

/// Renormalize a normal map level in place: treat each texel's RGB as a
/// tangent-space vector, normalize it, and re-encode. Box/Lanczos averaging
/// shortens normals near detail; renormalizing keeps lighting stable across
/// the mip chain (matches Godot's `generate_mipmaps(renormalize=true)`).
fn renormalize_normals(img: &mut ImageBuffer<Rgba<u8>, Vec<u8>>) {
    for px in img.pixels_mut() {
        let x = px.0[0] as f32 / 127.5 - 1.0;
        let y = px.0[1] as f32 / 127.5 - 1.0;
        let z = px.0[2] as f32 / 127.5 - 1.0;
        let len = (x * x + y * y + z * z).sqrt();
        if len > 1e-6 {
            let inv = 1.0 / len;
            px.0[0] = (((x * inv) * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            px.0[1] = (((y * inv) * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            px.0[2] = (((z * inv) * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Compress one mip level into `out`. For block formats the level is first
/// padded (edge-replicated) to a multiple of 4 in each dimension, then
/// compressed; the resulting block count matches
/// `RmipFormat::level_byte_size`, which is what wgpu expects on upload.
fn encode_level(
    format: RmipFormat,
    img: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if !format.is_block_compressed() {
        out.extend_from_slice(img.as_raw());
        return Ok(());
    }
    encode_block_level(format, img, out)
}

/// Block compression is the one part of baking that needs native code:
/// `intel_tex_2` is an ISPC (C) library with no wasm target. Everything else in
/// this module is pure Rust and builds for the web unchanged, which is why the
/// cut is here rather than around the whole module — the web editor keeps mip
/// generation and the uncompressed formats.
///
/// The web arm errors rather than silently emitting zeroed blocks. Zeroes would
/// still satisfy `level_byte_size`, so they would upload to wgpu cleanly and
/// surface as corrupt textures with nothing pointing back at this function.
#[cfg(target_arch = "wasm32")]
fn encode_block_level(
    format: RmipFormat,
    _img: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    _out: &mut Vec<u8>,
) -> Result<(), String> {
    Err(format!(
        "cannot encode {format:?}: block compression needs the native ISPC \
         encoder, which has no web build — bake this texture on desktop"
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn encode_block_level(
    format: RmipFormat,
    img: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    link_crt_slots();
    let (w, h) = (img.width(), img.height());

    // Pad to a multiple of 4 by clamping to the edge texel.
    let pw = w.div_ceil(4) * 4;
    let ph = h.div_ceil(4) * 4;
    let padded = pad_rgba_clamp(img, pw, ph);
    let surface = intel_tex::RgbaSurface {
        data: &padded,
        width: pw,
        height: ph,
        stride: pw * 4,
    };

    match format {
        RmipFormat::Bc7RgbaUnormSrgb | RmipFormat::Bc7RgbaUnorm => {
            // Alpha-aware settings only matter for textures that actually use
            // alpha; opaque settings are faster and avoid wasting a mode bit.
            let has_alpha = img.pixels().any(|p| p.0[3] != 255);
            let settings = if has_alpha {
                intel_tex::bc7::alpha_basic_settings()
            } else {
                intel_tex::bc7::opaque_basic_settings()
            };
            out.extend_from_slice(&intel_tex::bc7::compress_blocks(&settings, &surface));
        }
        RmipFormat::Bc1RgbaUnormSrgb | RmipFormat::Bc1RgbaUnorm => {
            out.extend_from_slice(&intel_tex::bc1::compress_blocks(&surface));
        }
        RmipFormat::Bc3RgbaUnormSrgb | RmipFormat::Bc3RgbaUnorm => {
            out.extend_from_slice(&intel_tex::bc3::compress_blocks(&surface));
        }
        RmipFormat::Bc5RgUnorm => {
            // BC5 takes a tightly-packed 2-channel (R,G) surface.
            let rg = extract_channels::<2>(&padded);
            let rg_surface = intel_tex::RgSurface {
                data: &rg,
                width: pw,
                height: ph,
                stride: pw * 2,
            };
            out.extend_from_slice(&intel_tex::bc5::compress_blocks(&rg_surface));
        }
        RmipFormat::Bc4RUnorm => {
            let r = extract_channels::<1>(&padded);
            let r_surface = intel_tex::RSurface {
                data: &r,
                width: pw,
                height: ph,
                stride: pw,
            };
            out.extend_from_slice(&intel_tex::bc4::compress_blocks(&r_surface));
        }
        RmipFormat::Astc4x4RgbaUnormSrgb | RmipFormat::Astc4x4RgbaUnorm => {
            out.extend_from_slice(&encode_astc(&padded, pw, ph));
        }
        RmipFormat::Rgba8UnormSrgb | RmipFormat::Rgba8Unorm => unreachable!("handled above"),
    }
    Ok(())
}

/// The ASTC half of the library behind `intel_tex_2`. The crate links it and
/// never calls it: its own `astc` module stops at an `unimplemented!()`.
#[cfg(not(target_arch = "wasm32"))]
mod ispc_astc {
    #[repr(C)]
    pub struct Surface {
        pub pixels: *const u8,
        pub width: i32,
        pub height: i32,
        pub stride: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct Settings {
        block_width: i32,
        block_height: i32,
        channels: i32,
        fast_skip_threshold: i32,
        refine_iterations: i32,
    }

    unsafe extern "C" {
        pub fn GetProfile_astc_fast(settings: *mut Settings, block_width: i32, block_height: i32);
        pub fn GetProfile_astc_alpha_fast(settings: *mut Settings, block_width: i32, block_height: i32);
        pub fn CompressBlocksASTC(surface: *const Surface, out: *mut u8, settings: *mut Settings);
    }
}

/// RGBA8 pixels, whole blocks of them, as ASTC 4x4.
#[cfg(not(target_arch = "wasm32"))]
fn encode_astc(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    link_crt_slots();
    // The encoder takes as many blocks at once as the CPU has lanes (16 at
    // most), so a narrower row is widened to that for it to read inside of.
    const LANES: usize = 16;
    let row = width as usize * 4;
    assert!(width.is_multiple_of(4) && height.is_multiple_of(4) && rgba.len() == row * height as usize);
    let (across, down) = ((width / 4) as usize, (height / 4) as usize);
    let wide = across.next_multiple_of(LANES);
    let mut padded = Vec::new();
    let pixels = if wide == across {
        rgba
    } else {
        padded.resize(wide * 16 * height as usize, 0);
        for (to, from) in padded.chunks_exact_mut(wide * 16).zip(rgba.chunks_exact(row)) {
            to[..row].copy_from_slice(from);
        }
        &padded
    };
    let mut out = vec![0u8; wide * down * 16];
    let surface = ispc_astc::Surface {
        pixels: pixels.as_ptr(),
        width: wide as i32 * 4,
        height: height as i32,
        stride: wide as i32 * 16,
    };
    let mut settings = ispc_astc::Settings::default();
    let clear = rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
    // SAFETY: both structs are laid out as the library's own, `pixels` holds
    // `height` rows of `stride` bytes, and `out` has 16 bytes for every block.
    unsafe {
        if clear {
            ispc_astc::GetProfile_astc_alpha_fast(&mut settings, 4, 4);
        } else {
            ispc_astc::GetProfile_astc_fast(&mut settings, 4, 4);
        }
        ispc_astc::CompressBlocksASTC(&surface, out.as_mut_ptr(), &mut settings);
    }
    if wide != across {
        out = out.chunks_exact(wide * 16).flat_map(|row| &row[..across * 16]).copied().collect();
    }
    out
}

/// Re-encode a BC `.rmip` as ASTC, for a game packed for a phone or tablet:
/// their GPUs read ASTC and not BC. `Ok(None)` for a file with nothing to
/// change. Every level is converted as it is, so the mip chain keeps what the
/// original bake did to it (renormalized normals, alpha-weighted colour).
#[cfg(not(target_arch = "wasm32"))]
pub fn to_astc(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    if bytes.len() < HEADER_LEN || bytes[..4] != MAGIC {
        return Err("not an .rmip file".into());
    }
    let field = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (width, height, mips) = (field(8), field(12), field(16));
    let format = RmipFormat::from_code(field(20)).ok_or("unknown pixel format")?;
    if !format.is_bc() {
        return Ok(None);
    }
    let target = if format.is_srgb() { RmipFormat::Astc4x4RgbaUnormSrgb } else { RmipFormat::Astc4x4RgbaUnorm };
    let mut out = bytes[..HEADER_LEN].to_vec();
    out[4..8].copy_from_slice(&VERSION.to_le_bytes());
    out[20..24].copy_from_slice(&target.code().to_le_bytes());
    let mut at = HEADER_LEN;
    for level in 0..mips {
        let (w, h) = ((width >> level.min(31)).max(1), (height >> level.min(31)).max(1));
        let pixels = bytes
            .get(at..)
            .and_then(|data| crate::decode::decode_level(format, data, w, h))
            .ok_or("the file is cut short")?;
        out.extend_from_slice(&encode_astc(&pixels, w.div_ceil(4) * 4, h.div_ceil(4) * 4));
        at += format.level_byte_size(w, h);
    }
    Ok(Some(out))
}

/// Build a `pw × ph` RGBA8 buffer from `img`, replicating the right/bottom
/// edge texels into the padding region.
///
/// Native-only: block compression is the sole caller, and that needs ISPC.
#[cfg(not(target_arch = "wasm32"))]
fn pad_rgba_clamp(img: &ImageBuffer<Rgba<u8>, Vec<u8>>, pw: u32, ph: u32) -> Vec<u8> {
    let (w, h) = (img.width(), img.height());
    if w == pw && h == ph {
        return img.as_raw().clone();
    }
    let src = img.as_raw();
    let mut out = vec![0u8; (pw * ph * 4) as usize];
    for y in 0..ph {
        let sy = y.min(h - 1);
        for x in 0..pw {
            let sx = x.min(w - 1);
            let s = ((sy * w + sx) * 4) as usize;
            let d = ((y * pw + x) * 4) as usize;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

/// Take the first `N` channels of an RGBA8 buffer into a tightly-packed
/// `N`-channel buffer (for BC4's R / BC5's RG surfaces).
///
/// Native-only, for the same reason as [`pad_rgba_clamp`].
#[cfg(not(target_arch = "wasm32"))]
fn extract_channels<const N: usize>(rgba: &[u8]) -> Vec<u8> {
    let texels = rgba.len() / 4;
    let mut out = Vec::with_capacity(texels * N);
    for t in 0..texels {
        out.extend_from_slice(&rgba[t * 4..t * 4 + N]);
    }
    out
}

// ── Backwards-compatible thin wrappers ──────────────────────────────────
// Older call sites passed an `RmipFormat` purely to signal sRGB vs linear.
// These map that onto the new role-based API with compression enabled.

/// Deprecated shim: bake with default params, inferring the role from a
/// storage format flag (`Rgba8Unorm` → linear data, else color).
pub fn bake_from_image_bytes(bytes: &[u8], format: RmipFormat) -> Result<Vec<u8>, String> {
    let role = if format.is_srgb() {
        TextureRole::Color
    } else {
        TextureRole::LinearData
    };
    bake_image(
        bytes,
        BakeParams {
            role,
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Solid-color RGBA8 buffer of `w × h`, with optional alpha.
    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        rgba.iter().copied().cycle().take((w * h * 4) as usize).collect()
    }

    /// Parse the `.rmip` header into (version, width, height, mips, format).
    fn header(bytes: &[u8]) -> (u32, u32, u32, u32, RmipFormat) {
        assert_eq!(&bytes[0..4], &MAGIC, "magic");
        let r = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        (
            r(4),
            r(8),
            r(12),
            r(16),
            RmipFormat::from_code(r(20)).expect("known format"),
        )
    }

    /// The payload length must equal the format's computed mip-chain size.
    fn assert_payload_matches(bytes: &[u8]) {
        let (_, w, h, mips, fmt) = header(bytes);
        assert_eq!(
            bytes.len() - HEADER_LEN,
            fmt.payload_size(w, h, mips),
            "payload size mismatch for {fmt:?} {w}x{h} mips={mips}",
        );
    }

    /// PLATEAU ships its textures as TIFF. Before the decoder was enabled every
    /// one failed here and stayed embedded raw in the model, which crashed
    /// Bevy's glTF loader on the next load.
    #[test]
    fn a_desktop_texture_converts_for_phones() {
        for role in [TextureRole::Color, TextureRole::NormalMap, TextureRole::LinearData] {
            let params = BakeParams { role, ..Default::default() };
            let bc = bake_rgba8(&solid(60, 20, [200, 100, 50, 255]), 60, 20, params).unwrap();
            let astc = to_astc(&bc).unwrap().expect("a BC file is converted");
            assert_payload_matches(&astc);
            let (before, after) = (header(&bc), header(&astc));
            assert_eq!((before.1, before.2, before.3), (after.1, after.2, after.3));
            assert!(!after.4.is_bc() && after.4.is_block_compressed());
            assert_eq!(before.4.is_srgb(), after.4.is_srgb());
            // One already converted is left alone.
            assert!(to_astc(&astc).unwrap().is_none());
        }
        assert!(to_astc(b"RMIP").is_err());
    }

    #[test]
    fn a_tiff_bakes_like_any_other_texture() {
        let mut tiff = Vec::new();
        image::RgbaImage::from_raw(8, 8, solid(8, 8, [200, 100, 50, 255]))
            .unwrap()
            .write_to(&mut std::io::Cursor::new(&mut tiff), image::ImageFormat::Tiff)
            .unwrap();
        assert!(tiff.starts_with(b"II*\0") || tiff.starts_with(b"MM\0*"), "a TIFF");
        let rmip = bake_image(&tiff, BakeParams::default()).expect("a TIFF decodes");
        assert_eq!(header(&rmip).1, 8);
        assert_payload_matches(&rmip);
    }

    #[test]
    fn format_block_math() {
        // BC7: 1 byte/px → 16 bytes per 4×4 block.
        assert_eq!(RmipFormat::Bc7RgbaUnorm.level_byte_size(8, 8), 64);
        // Mip levels below 4px round up to a single full block.
        assert_eq!(RmipFormat::Bc7RgbaUnorm.level_byte_size(2, 2), 16);
        assert_eq!(RmipFormat::Bc7RgbaUnorm.level_byte_size(1, 1), 16);
        // 8×8 BC7 chain = 64 + 16 + 16 + 16.
        assert_eq!(RmipFormat::Bc7RgbaUnorm.payload_size(8, 8, 4), 112);
        // BC1/BC4 are half the bytes per block.
        assert_eq!(RmipFormat::Bc1RgbaUnorm.level_byte_size(8, 8), 32);
        // Uncompressed is plain w*h*4.
        assert_eq!(RmipFormat::Rgba8Unorm.level_byte_size(8, 8), 256);
    }

    #[test]
    fn color_high_quality_is_bc7_srgb() {
        let px = solid(8, 8, [200, 100, 50, 255]);
        let out = bake_rgba8(&px, 8, 8, BakeParams::default()).unwrap();
        let (ver, w, h, mips, fmt) = header(&out);
        assert_eq!(ver, VERSION);
        assert_eq!((w, h), (8, 8));
        assert_eq!(mips, 4);
        assert_eq!(fmt, RmipFormat::Bc7RgbaUnormSrgb);
        assert!(fmt.is_srgb());
        assert_payload_matches(&out);
    }

    #[test]
    fn normal_map_is_bc5() {
        let px = solid(16, 16, [128, 128, 255, 255]);
        let out = bake_rgba8(
            &px,
            16,
            16,
            BakeParams {
                role: TextureRole::NormalMap,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, _, _, _, fmt) = header(&out);
        assert_eq!(fmt, RmipFormat::Bc5RgUnorm);
        assert!(!fmt.is_srgb());
        assert_payload_matches(&out);
    }

    #[test]
    fn linear_data_low_quality_picks_bc1_or_bc3_on_alpha() {
        // Opaque → BC1.
        let opaque = solid(8, 8, [10, 20, 30, 255]);
        let out = bake_rgba8(
            &opaque,
            8,
            8,
            BakeParams {
                role: TextureRole::LinearData,
                high_quality: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(header(&out).4, RmipFormat::Bc1RgbaUnorm);

        // Has alpha → BC3.
        let alpha = solid(8, 8, [10, 20, 30, 128]);
        let out = bake_rgba8(
            &alpha,
            8,
            8,
            BakeParams {
                role: TextureRole::LinearData,
                high_quality: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(header(&out).4, RmipFormat::Bc3RgbaUnorm);
    }

    #[test]
    fn uncompressed_path_roundtrips_sizes() {
        let px = solid(8, 8, [1, 2, 3, 4]);
        let out = bake_rgba8(
            &px,
            8,
            8,
            BakeParams {
                role: TextureRole::Color,
                compress: false,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, _, _, _, fmt) = header(&out);
        assert_eq!(fmt, RmipFormat::Rgba8UnormSrgb);
        assert_payload_matches(&out);
    }

    #[test]
    fn non_aligned_bc_base_is_rounded_to_block_size() {
        // A 5×5 normal map (not a multiple of 4) must be stored at block-aligned
        // dimensions, or wgpu rejects the BC5 texture on upload (the project-load
        // crash). The base rounds 5→8 and the payload stays self-consistent.
        let px = solid(5, 5, [128, 128, 255, 255]);
        let out = bake_rgba8(
            &px,
            5,
            5,
            BakeParams {
                role: TextureRole::NormalMap,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, w, h, _, fmt) = header(&out);
        assert_eq!(fmt, RmipFormat::Bc5RgUnorm);
        assert_eq!((w, h), (8, 8), "BC base rounded up to a multiple of 4");
        assert_eq!((w % 4, h % 4), (0, 0));
        assert_payload_matches(&out);
    }

    #[test]
    fn non_aligned_uncompressed_keeps_exact_dimensions() {
        // Uncompressed RGBA8 has no block constraint, so a 5×5 image is stored
        // as-is (not resized).
        let px = solid(5, 5, [1, 2, 3, 255]);
        let out = bake_rgba8(
            &px,
            5,
            5,
            BakeParams {
                role: TextureRole::Color,
                compress: false,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, w, h, _, fmt) = header(&out);
        assert_eq!(fmt, RmipFormat::Rgba8UnormSrgb);
        assert_eq!((w, h), (5, 5), "uncompressed needs no block alignment");
        assert_payload_matches(&out);
    }

    #[test]
    fn max_size_clamps_longest_side() {
        let px = solid(32, 16, [255, 0, 0, 255]);
        let out = bake_rgba8(
            &px,
            32,
            16,
            BakeParams {
                max_size: 8,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, w, h, _, _) = header(&out);
        assert_eq!((w, h), (8, 4), "aspect-preserving clamp to longest side");
        assert_payload_matches(&out);
    }

    /// Hair cards: one-texel brown strands three texels apart over clear black
    /// gaps, shrunk to a quarter on import and halved again for the next mip.
    /// Averaging colour and alpha apart let the gaps' black in, and every
    /// texel came out nearly black at a quarter opacity; the cards drew as a
    /// dark veil that caught the sky as a pale halo round a character's head.
    /// Each level keeps the strands' colour, at the coverage they really have.
    #[test]
    fn shrinking_keeps_the_colour_of_detail_over_clear_gaps() {
        let (w, h) = (64u32, 64u32);
        let strand = [180u8, 120, 60];
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _y in 0..h {
            for x in 0..w {
                if x % 4 == 0 {
                    px.extend_from_slice(&[strand[0], strand[1], strand[2], 255]);
                } else {
                    px.extend_from_slice(&[0, 0, 0, 0]);
                }
            }
        }
        let out = bake_rgba8(&px, w, h, BakeParams { max_size: 16, compress: false, ..Default::default() }).unwrap();
        let (_, bw, bh, _, _) = header(&out);
        let level0 = &out[HEADER_LEN..HEADER_LEN + (bw * bh * 4) as usize];
        let level1 = &out[HEADER_LEN + (bw * bh * 4) as usize..][..((bw / 2) * (bh / 2) * 4) as usize];
        for (name, level) in [("shrunk to a quarter", level0), ("its next mip", level1)] {
            let n = (level.len() / 4) as f32;
            let mean = |c: usize| level.chunks_exact(4).map(|p| f32::from(p[c])).sum::<f32>() / n;
            let (r, g, b, a) = (mean(0), mean(1), mean(2), mean(3) / 255.0);
            assert!((0.18..0.32).contains(&a), "{name}: {:.0}% opaque, the strands cover 25%", a * 100.0);
            for (got, want) in [(r, strand[0]), (g, strand[1]), (b, strand[2])] {
                assert!((got - f32::from(want)).abs() < 12.0, "{name}: colour ({r:.0}, {g:.0}, {b:.0}), the strands are {strand:?}");
            }
        }
    }

    /// An opaque image resizes exactly as before.
    #[test]
    fn opaque_images_resize_as_before() {
        let px = solid(16, 16, [200, 100, 50, 255]);
        let out = bake_rgba8(&px, 16, 16, BakeParams { max_size: 8, compress: false, ..Default::default() }).unwrap();
        let level0 = &out[HEADER_LEN..HEADER_LEN + 8 * 8 * 4];
        assert!(level0.chunks_exact(4).all(|p| p == [200, 100, 50, 255]));
    }

    #[test]
    fn renormalize_keeps_unit_length() {
        // A skewed normal that isn't unit length should be pushed back toward
        // the unit sphere after renormalization.
        let mut img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(2, 2, Rgba([200, 200, 200, 255]));
        renormalize_normals(&mut img);
        let p = img.get_pixel(0, 0).0;
        let x = p[0] as f32 / 127.5 - 1.0;
        let y = p[1] as f32 / 127.5 - 1.0;
        let z = p[2] as f32 / 127.5 - 1.0;
        let len = (x * x + y * y + z * z).sqrt();
        assert!((len - 1.0).abs() < 0.02, "len {len} not ~1");
    }
}
