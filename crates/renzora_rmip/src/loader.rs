//! Bevy `AssetLoader` for `.rmip` files.

use bevy::asset::{io::Reader, AssetLoader, LoadContext, RenderAssetUsages};
use bevy::image::{CompressedImageFormatSupport, CompressedImageFormats, Image, ImageLoaderSettings, ImageSampler};
use bevy::prelude::{App, AssetApp, Plugin};
use bevy::reflect::TypePath;
use bevy::render::render_resource::{
    AstcBlock, AstcChannel, Extent3d, TextureDataOrder, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
};
use thiserror::Error;

use crate::{RmipFormat, HEADER_LEN, MAGIC, VERSION};

/// Registers the `.rmip` loader. In `finish`, because what the loader does
/// depends on which formats the GPU reads, and that is known only once the
/// renderer has started.
pub struct RmipPlugin;

impl Plugin for RmipPlugin {
    fn build(&self, app: &mut App) {
        app.preregister_asset_loader::<RmipAssetLoader>(&["rmip"]);
    }

    fn finish(&self, app: &mut App) {
        let supported = app.world().get_resource::<CompressedImageFormatSupport>().map(|s| s.0);
        app.register_asset_loader(RmipAssetLoader { supported });
    }
}

/// AssetLoader implementation for `.rmip` files. Registered by
/// [`RmipPlugin`]. Bevy uploads
/// `Image::data` to wgpu honoring the descriptor's `mip_level_count`,
/// laying the levels out one after another in memory — exactly the on-
/// disk layout — so we don't have to do anything special at upload time.
#[derive(TypePath)]
pub struct RmipAssetLoader {
    /// The compressed formats the GPU reads. `None` without a renderer (a
    /// headless server), where nothing is uploaded and every file is as good
    /// as another.
    supported: Option<CompressedImageFormats>,
}

/// Largest base dimension of the `#low` streaming subasset. 256 keeps distant
/// surfaces looking acceptable (they only ever sample small mips anyway) while
/// cutting a 2048² BC7 from ~5.6 MB to ~87 KB of GPU memory.
pub const LOW_RES_CAP: u32 = 256;

#[derive(Debug, Error)]
pub enum RmipLoadError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("file too small for header (got {0} bytes, need {1})")]
    TooSmall(usize, usize),
    #[error("bad magic; expected RMIP")]
    BadMagic,
    #[error("unsupported version {0}; this build expects {1}")]
    UnsupportedVersion(u32, u32),
    #[error("zero-sized image")]
    ZeroSize,
    #[error("unknown pixel format code {0}")]
    UnknownFormat(u32),
    #[error("this device cannot read {0:?} textures")]
    Unsupported(RmipFormat),
    #[error("mip data truncated: expected {expected} bytes, got {actual}")]
    Truncated { expected: usize, actual: usize },
}

impl AssetLoader for RmipAssetLoader {
    type Asset = Image;
    // We use `ImageLoaderSettings` rather than `()` so that Bevy's GLB
    // loader — which calls `load_context.load::<Image, ImageLoaderSettings>(...)`
    // for every embedded texture URI — can route through us without tripping
    // a settings-type-mismatch error. Old projects (pre-0921dc8) baked `.rmip`
    // URIs directly into the GLB JSON; with this loader's settings type
    // matching, the load goes through cleanly. Settings are otherwise advisory
    // — the format (sRGB vs linear) is baked into the `.rmip` header at import
    // time, so we ignore `is_srgb`/`format`/etc here.
    type Settings = ImageLoaderSettings;
    type Error = RmipLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &ImageLoaderSettings,
        load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;

        if bytes.len() < HEADER_LEN {
            return Err(RmipLoadError::TooSmall(bytes.len(), HEADER_LEN));
        }
        if bytes[0..4] != MAGIC {
            return Err(RmipLoadError::BadMagic);
        }

        // v1 was uncompressed-only; v2 added block-compressed formats. Both
        // share the same header + payload layout, so accept either.
        let version = u32_le(&bytes, 4);
        if version != 1 && version != VERSION {
            return Err(RmipLoadError::UnsupportedVersion(version, VERSION));
        }

        let width = u32_le(&bytes, 8);
        let height = u32_le(&bytes, 12);
        let mip_count = u32_le(&bytes, 16);
        let format_code = u32_le(&bytes, 20);

        if width == 0 || height == 0 || mip_count == 0 {
            return Err(RmipLoadError::ZeroSize);
        }

        let mut rmip_format =
            RmipFormat::from_code(format_code).ok_or(RmipLoadError::UnknownFormat(format_code))?;

        // Expected payload = sum of every mip level's byte size, computed with
        // block granularity for the compressed formats.
        let expected = rmip_format.payload_size(width, height, mip_count);
        let actual = bytes.len() - HEADER_LEN;
        if actual < expected {
            return Err(RmipLoadError::Truncated { expected, actual });
        }

        // Block-compressed textures must be uploaded with block-aligned base
        // dimensions or wgpu rejects the texture ("Width N is not a multiple of
        // <fmt>'s block width"). `aligned_upload` rounds the descriptor up to
        // the block size and caps the mip chain at the levels that still line up
        // with the stored data (see its doc comment). For files baked after the
        // bake-side alignment fix — and all uncompressed files — it's a no-op.
        let (aligned_w, aligned_h, usable_mips, mut used_bytes) =
            aligned_upload(rmip_format, width, height, mip_count);

        // Uploading a format the GPU lacks is not an error Bevy can report: the
        // game dies. A phone game's textures are converted when it is packed,
        // so this is for one that was packed some other way (a browser game
        // opened on a phone): four to eight times the memory, but it runs.
        let asset_usage = full_tier_usage(wgpu_format(rmip_format));
        let (mut width, mut height) = (width, height);
        if self.supported.is_some_and(|s| !s.supports(wgpu_format(rmip_format))) {
            if !rmip_format.is_bc() {
                return Err(RmipLoadError::Unsupported(rmip_format));
            }
            let pixels = decompress(rmip_format, &bytes[HEADER_LEN..], (width, height), (aligned_w, aligned_h), usable_mips)
                .ok_or(RmipLoadError::Truncated { expected, actual })?;
            bytes.truncate(HEADER_LEN);
            bytes.extend_from_slice(&pixels);
            used_bytes = pixels.len();
            (width, height) = (aligned_w, aligned_h);
            rmip_format = if rmip_format.is_srgb() { RmipFormat::Rgba8UnormSrgb } else { RmipFormat::Rgba8Unorm };
        }
        let format = wgpu_format(rmip_format);

        let pixels = bytes[HEADER_LEN..HEADER_LEN + used_bytes].to_vec();

        // Texture-streaming low tier: a `#low` labeled subasset holding only
        // the tail of the mip chain (base dimension capped at
        // [`LOW_RES_CAP`]). The payload lays mips out largest→smallest, so the
        // low tier is a contiguous byte slice — near-free to produce. The
        // distance-driven streamer swaps material handles between the main
        // asset and this subasset; when nothing holds the main handle any
        // more, Bevy unloads the full-resolution texture entirely.
        {
            let mut skip = 0u32;
            while skip + 1 < usable_mips
                && (width >> skip).max(1).max((height >> skip).max(1)) > LOW_RES_CAP
            {
                skip += 1;
            }
            let offset: usize = (0..skip)
                .map(|l| {
                    rmip_format.level_byte_size((width >> l).max(1), (height >> l).max(1))
                })
                .sum();
            let low_w = (width >> skip).max(1);
            let low_h = (height >> skip).max(1);
            // A mid-chain level's dims may not be block-aligned; as the *base*
            // level of a new texture they must be. The stored block counts are
            // identical (div_ceil), so only the descriptor changes — same
            // reasoning as the legacy-file path above.
            let (low_aw, low_ah, low_mips, low_bytes) =
                aligned_upload(rmip_format, low_w, low_h, usable_mips - skip);
            let low_pixels =
                bytes[HEADER_LEN + offset..HEADER_LEN + offset + low_bytes].to_vec();
            let low_image = Image {
                data: Some(low_pixels),
                data_order: TextureDataOrder::default(),
                texture_descriptor: TextureDescriptor {
                    label: None,
                    size: Extent3d {
                        width: low_aw,
                        height: low_ah,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: low_mips,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format,
                    usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                sampler: ImageSampler::Default,
                texture_view_descriptor: None,
                // Render-world only: nothing reads low-tier pixels on the CPU,
                // so don't keep a main-world copy alive.
                asset_usage: RenderAssetUsages::RENDER_WORLD,
                copy_on_resize: false,
            };
            load_context.add_labeled_asset("low".to_string(), low_image);
        }

        let image = Image {
            data: Some(pixels),
            // The `.rmip` payload lays mips out from largest to smallest,
            // which matches Bevy's default `MipMajor` order.
            data_order: TextureDataOrder::default(),
            texture_descriptor: TextureDescriptor {
                label: None,
                size: Extent3d {
                    width: aligned_w,
                    height: aligned_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: usable_mips,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            // `ImageSampler::Default` lets the global ImagePlugin sampler
            // (linear + anisotropic, configured at app build) apply on
            // first sample. Mipmaps + anisotropic together are what give
            // the "Godot-quality" look on oblique surfaces.
            sampler: ImageSampler::Default,
            texture_view_descriptor: None,
            asset_usage,
            copy_on_resize: false,
        };

        Ok(image)
    }

    fn extensions(&self) -> &[&str] {
        &["rmip"]
    }
}

/// A small version of the `.rmip` at `path` for a thumbnail: the levels of its
/// mip chain from the first one no bigger than `max` on its longest side down,
/// read straight from the file, so nothing above that size is read at all.
///
/// The asset browser showed every `.rmip` as a blank tile: its thumbnails were
/// made by decoding pixels on the CPU, and these are mostly block-compressed,
/// which nothing there can decode. They do not need decoding to be shown: the
/// GPU samples a block-compressed texture as it is, and the file already holds
/// every smaller size. A 2048 px BC7 texture's preview is about 87 KB read
/// from a 5.6 MB file. Blocking, so call it off the main thread.
pub fn preview_image(path: &std::path::Path, max: u32) -> Result<Image, RmipLoadError> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(path)?;
    let mut header = [0u8; HEADER_LEN];
    file.read_exact(&mut header)?;
    if header[0..4] != MAGIC {
        return Err(RmipLoadError::BadMagic);
    }
    let version = u32_le(&header, 4);
    if version != 1 && version != VERSION {
        return Err(RmipLoadError::UnsupportedVersion(version, VERSION));
    }
    let width = u32_le(&header, 8);
    let height = u32_le(&header, 12);
    let mip_count = u32_le(&header, 16);
    let format_code = u32_le(&header, 20);
    if width == 0 || height == 0 || mip_count == 0 {
        return Err(RmipLoadError::ZeroSize);
    }
    let rmip_format =
        RmipFormat::from_code(format_code).ok_or(RmipLoadError::UnknownFormat(format_code))?;

    // Same level choice as the `#low` tier above, against `max` instead.
    let (_, _, usable_mips, _) = aligned_upload(rmip_format, width, height, mip_count);
    let mut skip = 0u32;
    while skip + 1 < usable_mips && (width >> skip).max(1).max((height >> skip).max(1)) > max {
        skip += 1;
    }
    let offset: usize = (0..skip)
        .map(|l| rmip_format.level_byte_size((width >> l).max(1), (height >> l).max(1)))
        .sum();
    let low_w = (width >> skip).max(1);
    let low_h = (height >> skip).max(1);
    let (aw, ah, mips, bytes) = aligned_upload(rmip_format, low_w, low_h, usable_mips - skip);

    file.seek(SeekFrom::Start((HEADER_LEN + offset) as u64))?;
    let mut pixels = vec![0u8; bytes];
    file.read_exact(&mut pixels).map_err(|_| RmipLoadError::Truncated {
        expected: HEADER_LEN + offset + bytes,
        actual: file.metadata().map_or(0, |m| m.len() as usize),
    })?;

    Ok(Image {
        data: Some(pixels),
        data_order: TextureDataOrder::default(),
        texture_descriptor: TextureDescriptor {
            label: None,
            size: Extent3d { width: aw, height: ah, depth_or_array_layers: 1 },
            mip_level_count: mips,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: wgpu_format(rmip_format),
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        sampler: ImageSampler::Default,
        texture_view_descriptor: None,
        // Only ever drawn; no CPU reader can use block-compressed pixels.
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        copy_on_resize: false,
    })
}

/// The first `mips` levels of a BC payload as the RGBA8 levels of a texture
/// whose base is `aligned` (see [`aligned_upload`], which picks both).
fn decompress(
    format: RmipFormat,
    payload: &[u8],
    stored: (u32, u32),
    aligned: (u32, u32),
    mips: u32,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    for level in 0..mips {
        let (w, h) = ((stored.0 >> level).max(1), (stored.1 >> level).max(1));
        let pixels = crate::decode::decode_level(format, payload.get(at..)?, w, h)?;
        // The two sizes round up to the same blocks, so the rows match.
        out.extend(crate::decode::crop(&pixels, (aligned.0 >> level).max(1), (aligned.1 >> level).max(1)));
        at += format.level_byte_size(w, h);
    }
    Some(out)
}

/// Where a full-tier texture's pixels are kept once it reaches the GPU.
///
/// Every CPU reader of image pixels in the engine (terrain texture arrays,
/// sprite alpha picking, atlas baking, thumbnails) works on uncompressed
/// pixels and refuses a block-compressed format, so a BC texture's main-world
/// copy is memory nothing can use: on a model with 85 BC textures it was
/// about 260 MB held for the whole session. An uncompressed `.rmip` keeps its
/// copy, because a terrain layer can point at one and builds its array from it.
fn full_tier_usage(format: TextureFormat) -> RenderAssetUsages {
    if format.is_compressed() {
        RenderAssetUsages::RENDER_WORLD
    } else {
        RenderAssetUsages::default()
    }
}

/// Map a `.rmip` storage format to its wgpu `TextureFormat`. The BC formats
/// require the adapter's `TEXTURE_COMPRESSION_BC` feature, which Bevy enables
/// by default on any desktop GPU that supports it; ASTC is the same on phones.
fn wgpu_format(format: RmipFormat) -> TextureFormat {
    match format {
        RmipFormat::Rgba8UnormSrgb => TextureFormat::Rgba8UnormSrgb,
        RmipFormat::Rgba8Unorm => TextureFormat::Rgba8Unorm,
        RmipFormat::Bc7RgbaUnormSrgb => TextureFormat::Bc7RgbaUnormSrgb,
        RmipFormat::Bc7RgbaUnorm => TextureFormat::Bc7RgbaUnorm,
        RmipFormat::Bc5RgUnorm => TextureFormat::Bc5RgUnorm,
        RmipFormat::Bc1RgbaUnormSrgb => TextureFormat::Bc1RgbaUnormSrgb,
        RmipFormat::Bc1RgbaUnorm => TextureFormat::Bc1RgbaUnorm,
        RmipFormat::Bc3RgbaUnormSrgb => TextureFormat::Bc3RgbaUnormSrgb,
        RmipFormat::Bc3RgbaUnorm => TextureFormat::Bc3RgbaUnorm,
        RmipFormat::Bc4RUnorm => TextureFormat::Bc4RUnorm,
        RmipFormat::Astc4x4RgbaUnormSrgb => TextureFormat::Astc { block: AstcBlock::B4x4, channel: AstcChannel::UnormSrgb },
        RmipFormat::Astc4x4RgbaUnorm => TextureFormat::Astc { block: AstcBlock::B4x4, channel: AstcChannel::Unorm },
    }
}

fn u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Decide how to upload a stored `.rmip` of logical `width × height` with
/// `mip_count` levels in `format`, given that wgpu requires block-compressed
/// textures to have block-aligned base dimensions.
///
/// Returns `(aligned_width, aligned_height, usable_mips, used_bytes)`:
/// - the base dimensions rounded up to the format's block size (a no-op for
///   uncompressed formats and for already-aligned bakes);
/// - how many leading mip levels still line up between the stored layout
///   (`logical >> level`) and the layout wgpu derives from the aligned base
///   (`aligned >> level`) — they can diverge deep in the chain for legacy
///   non-aligned files, and those trailing levels must be dropped;
/// - the payload byte count for exactly those usable levels.
///
/// Level 0 always matches by construction, so `usable_mips >= 1`.
pub(crate) fn aligned_upload(
    format: RmipFormat,
    width: u32,
    height: u32,
    mip_count: u32,
) -> (u32, u32, u32, usize) {
    let (bw, bh) = format.block_dim();
    let aligned_w = width.div_ceil(bw) * bw;
    let aligned_h = height.div_ceil(bh) * bh;
    let mut usable_mips = 0u32;
    let mut used_bytes = 0usize;
    for level in 0..mip_count {
        let lw = (width >> level).max(1);
        let lh = (height >> level).max(1);
        let stored = (lw.div_ceil(bw), lh.div_ceil(bh));
        let aligned = (
            (aligned_w >> level).max(1).div_ceil(bw),
            (aligned_h >> level).max(1).div_ceil(bh),
        );
        if stored != aligned {
            break;
        }
        usable_mips += 1;
        used_bytes += format.level_byte_size(lw, lh);
    }
    (aligned_w, aligned_h, usable_mips, used_bytes)
}

#[cfg(test)]
mod tests {
    use super::{aligned_upload, decompress};
    use crate::{mip_count, RmipFormat};

    #[test]
    fn aligned_bc_file_is_unchanged() {
        // 256×256 BC5 is already block-aligned: full mip chain, full payload.
        let mips = mip_count(256, 256);
        let (aw, ah, usable, bytes) = aligned_upload(RmipFormat::Bc5RgUnorm, 256, 256, mips);
        assert_eq!((aw, ah), (256, 256));
        assert_eq!(usable, mips);
        assert_eq!(bytes, RmipFormat::Bc5RgUnorm.payload_size(256, 256, mips));
    }

    #[test]
    fn unpacked_levels_fill_the_texture_they_are_for() {
        // The awkward case: a base that is not whole blocks, whose chain is cut.
        for (w, h) in [(517, 300), (256, 64), (1, 1)] {
            let format = RmipFormat::Bc7RgbaUnorm;
            let mips = mip_count(w, h);
            let payload = vec![0u8; format.payload_size(w, h, mips)];
            let (aw, ah, usable, _) = aligned_upload(format, w, h, mips);
            let out = decompress(format, &payload, (w, h), (aw, ah), usable).unwrap();
            assert_eq!(out.len(), RmipFormat::Rgba8Unorm.payload_size(aw, ah, usable));
        }
    }

    #[test]
    fn uncompressed_is_never_aligned_or_capped() {
        // Uncompressed has 1×1 blocks: any size is valid, nothing is dropped.
        let mips = mip_count(517, 300);
        let (aw, ah, usable, bytes) = aligned_upload(RmipFormat::Rgba8Unorm, 517, 300, mips);
        assert_eq!((aw, ah), (517, 300));
        assert_eq!(usable, mips);
        assert_eq!(bytes, RmipFormat::Rgba8Unorm.payload_size(517, 300, mips));
    }

    #[test]
    fn legacy_non_aligned_bc_rounds_up_and_caps_chain() {
        // The crash case: a 517-wide BC5 normal map. The base rounds 517→520;
        // the chain diverges at the first level where 520>>l and 517>>l round to
        // different block counts (level 3: 17 vs 16 blocks wide), so the deepest
        // mips are dropped — but the texture now uploads instead of crashing.
        let mips = mip_count(517, 300); // height 300 is already block-aligned
        let (aw, ah, usable, bytes) = aligned_upload(RmipFormat::Bc5RgUnorm, 517, 300, mips);
        assert_eq!((aw, ah), (520, 300));
        assert_eq!(aw % 4, 0);
        assert_eq!(ah % 4, 0);
        assert_eq!(usable, 3);
        // used_bytes covers exactly the usable leading levels, by logical dims.
        let expect: usize = (0..usable)
            .map(|l| RmipFormat::Bc5RgUnorm.level_byte_size((517 >> l).max(1), (300 >> l).max(1)))
            .sum();
        assert_eq!(bytes, expect);
    }

    #[test]
    fn usable_mips_at_least_one_for_tiny_odd_bc() {
        // A 1×1 BC texture: rounds up to 4×4, single usable level, never panics.
        let (aw, ah, usable, bytes) = aligned_upload(RmipFormat::Bc7RgbaUnorm, 1, 1, 1);
        assert_eq!((aw, ah), (4, 4));
        assert_eq!(usable, 1);
        assert_eq!(bytes, RmipFormat::Bc7RgbaUnorm.level_byte_size(1, 1));
    }
}
