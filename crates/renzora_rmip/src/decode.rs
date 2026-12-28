//! Turning block-compressed levels back into pixels.
//!
//! The BC formats are a desktop thing: phones and tablets have no hardware for
//! them, and wgpu refuses the texture outright. Two callers need the pixels
//! back: the exporter, which re-encodes a phone game's textures in the format
//! phones do read ([`crate::bake::to_astc`]), and the loader, for a device that
//! meets a BC file anyway.

use crate::RmipFormat;

/// Decode one BC level of `width × height` to RGBA8. The result covers whole
/// blocks, so its row length and height are the level's, rounded up to 4.
/// `None` for a format that is not BC, or a level cut short.
///
/// A two-channel normal map gets its blue channel worked out from the other
/// two. The GPU returns 0 there for BC5, and the PBR shader rebuilds it only
/// for formats it knows to have two channels; no format this decodes into is
/// one of those, so a zero would point every normal into the surface.
pub fn decode_level(format: RmipFormat, data: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    use RmipFormat as F;
    let blocks_x = width.div_ceil(4) as usize;
    let blocks_y = height.div_ceil(4) as usize;
    let pitch = blocks_x * 16;
    let mut out = vec![0u8; pitch * blocks_y * 4];
    let size = format.bytes_per_block();
    let blocks = data.get(..blocks_x * blocks_y * size)?;
    for (i, block) in blocks.chunks_exact(size).enumerate() {
        let at = (i / blocks_x) * pitch * 4 + (i % blocks_x) * 16;
        let dest = &mut out[at..];
        match format {
            F::Bc1RgbaUnormSrgb | F::Bc1RgbaUnorm => bcdec_rs::bc1(block, dest, pitch),
            F::Bc3RgbaUnormSrgb | F::Bc3RgbaUnorm => bcdec_rs::bc3(block, dest, pitch),
            F::Bc7RgbaUnormSrgb | F::Bc7RgbaUnorm => bcdec_rs::bc7(block, dest, pitch),
            F::Bc4RUnorm => {
                let mut red = [0u8; 16];
                bcdec_rs::bc4(block, &mut red, 4, false);
                for (texel, r) in red.iter().enumerate() {
                    put(dest, pitch, texel, [*r, 0, 0, 255]);
                }
            }
            F::Bc5RgUnorm => {
                let mut rg = [0u8; 32];
                bcdec_rs::bc5(block, &mut rg, 8, false);
                for (texel, px) in rg.as_chunks::<2>().0.iter().enumerate() {
                    put(dest, pitch, texel, [px[0], px[1], normal_z(px[0], px[1]), 255]);
                }
            }
            F::Rgba8UnormSrgb | F::Rgba8Unorm | F::Astc4x4RgbaUnormSrgb | F::Astc4x4RgbaUnorm => return None,
        }
    }
    Some(out)
}

/// Write texel `texel` (0 to 15, row by row) of a block starting at `dest`.
fn put(dest: &mut [u8], pitch: usize, texel: usize, rgba: [u8; 4]) {
    let at = (texel / 4) * pitch + (texel % 4) * 4;
    dest[at..at + 4].copy_from_slice(&rgba);
}

/// The blue channel of a tangent-space normal with these red and green.
fn normal_z(r: u8, g: u8) -> u8 {
    let axis = |v: u8| v as f32 / 255.0 * 2.0 - 1.0;
    let (x, y) = (axis(r), axis(g));
    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
    ((z * 0.5 + 0.5) * 255.0).round() as u8
}

/// Cut whole-block RGBA8 pixels, as [`decode_level`] returns them for a level
/// `width` texels wide, down to `width × height`.
#[cfg(feature = "bevy")]
pub(crate) fn crop(pixels: &[u8], width: u32, height: u32) -> impl Iterator<Item = &u8> {
    let pitch = width.div_ceil(4) as usize * 16;
    pixels.chunks_exact(pitch).take(height as usize).flat_map(move |row| &row[..width as usize * 4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_land_in_their_own_corner() {
        // Two BC4 blocks side by side, one all 255 and one all 0.
        let white = [255, 255, 0, 0, 0, 0, 0, 0];
        let black = [0u8; 8];
        let data = [white, black].concat();
        let out = decode_level(RmipFormat::Bc4RUnorm, &data, 8, 4).unwrap();
        assert_eq!(out.len(), 8 * 4 * 4);
        for row in out.chunks_exact(32) {
            assert_eq!(&row[..4], &[255, 0, 0, 255]);
            assert_eq!(&row[28..], &[0, 0, 0, 255]);
        }
    }

    #[test]
    fn a_flat_normal_points_out_of_the_surface() {
        let half = [128, 128, 0, 0, 0, 0, 0, 0];
        let out = decode_level(RmipFormat::Bc5RgUnorm, &[half, half].concat(), 1, 1).unwrap();
        assert_eq!(&out[..4], &[128, 128, 255, 255]);
    }

    #[test]
    fn a_short_level_is_refused() {
        assert!(decode_level(RmipFormat::Bc7RgbaUnorm, &[0; 16], 8, 8).is_none());
    }
}
