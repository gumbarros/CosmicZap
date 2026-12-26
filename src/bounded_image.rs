//! Bounded decoding and PNG output for images displayed by CosmicZap.

use cosmiczap_engine::bounded_image::{THUMBNAIL, open};

pub use cosmiczap_engine::bounded_image::decode_photo;

/// Checks a received thumbnail's own image header before the frontend can
/// ask its renderer to allocate all of the declared pixels.
pub fn thumbnail_is_bounded(bytes: &[u8]) -> bool {
    open(bytes, THUMBNAIL).is_ok()
}

/// Writes straight-alpha RGBA pixels as a PNG.
pub fn save_png(
    path: &std::path::Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> anyhow::Result<()> {
    image::save_buffer(path, rgba, width, height, image::ColorType::Rgba8)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmiczap_engine::bounded_image::PHOTO;

    fn encode_png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::from_pixel(width, height, image::Rgb([80, 120, 180]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    /// A tiny valid PNG whose IHDR is patched to declare `side`x`side` pixels,
    /// the pixel bomb an attacker sends: a few bytes that decode to gigabytes.
    fn pixel_bomb_png(side: u32) -> Vec<u8> {
        let mut bytes = encode_png(8, 8);
        bytes[16..20].copy_from_slice(&side.to_be_bytes());
        bytes[20..24].copy_from_slice(&side.to_be_bytes());
        let mut crc = u32::MAX;
        for byte in &bytes[12..29] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ ((crc & 1).wrapping_neg() & 0xedb8_8320);
            }
        }
        bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
        bytes
    }

    #[test]
    fn a_photo_past_the_bound_is_refused_before_its_pixels() {
        assert!(decode_photo(&encode_png(8, 8)).is_ok());
        // Too long a side, then sides that fit but too many pixels.
        for side in [PHOTO.max_side + 1, 25_000] {
            assert!(decode_photo(&pixel_bomb_png(side)).is_err(), "{side}");
        }
    }

    #[test]
    fn inline_thumbnails_are_checked_by_their_encoded_dimensions() {
        assert!(thumbnail_is_bounded(&encode_png(8, 8)));
        assert!(!thumbnail_is_bounded(&pixel_bomb_png(
            THUMBNAIL.max_side + 1
        )));
        assert!(!thumbnail_is_bounded(b"not an image"));
    }
}
