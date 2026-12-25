use image::{ImageDecoder, ImageFormat};
/// The bound applied before a source is decoded: a per-side pixel cap and a
/// decoded-buffer allowance, both enforced before any buffer is reserved.
#[derive(Clone, Copy)]
pub struct Bound {
    pub max_side: u32,
    pub max_alloc: u64,
}

/// Inline thumbnails (`bytes://`) are tiny by nature, so they get a tight
/// bound that matches the animation loader's poster limits. This is the exact
/// zero-click vector (the `jpeg_thumbnail` drawn on opening a chat).
pub const THUMBNAIL: Bound = Bound {
    max_side: 4096,
    max_alloc: 64 * 1024 * 1024,
};

/// Downloaded full photos (`file://`) get a generous bound: the `image`
/// crate's own default 512 MiB ceiling,
/// plus a per-side cap far above any real photo that still blocks an absurdly
/// thin, long image which would slip under the allocation ceiling.
pub const PHOTO: Bound = Bound {
    max_side: 30_000,
    max_alloc: 512 * 1024 * 1024,
};

fn limits(bound: Bound) -> image::Limits {
    let mut limits = image::Limits::no_limits();
    limits.max_image_width = Some(bound.max_side);
    limits.max_image_height = Some(bound.max_side);
    limits.max_alloc = Some(bound.max_alloc);
    limits
}

/// A decoder held to the bound, with the turn the picture's EXIF asks for.
pub fn open(
    bytes: &[u8],
    bound: Bound,
) -> Result<(impl ImageDecoder + '_, image::metadata::Orientation), String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| err.to_string())?;
    reader.limits(limits(bound));
    let mut decoder = reader.into_decoder().map_err(|err| err.to_string())?;
    let orientation = decoder.orientation().map_err(|err| err.to_string())?;
    let mut limits = limits(bound);
    limits
        .reserve(decoder.total_bytes())
        .map_err(|err| err.to_string())?;
    decoder.set_limits(limits).map_err(|err| err.to_string())?;
    Ok((decoder, orientation))
}

/// Decodes a photo whole, with the pixels where the interface shows them:
/// within the bound its texture is held to, and turned as its EXIF says.
/// The display loader draws WebP and ignores the tag, so WebP stays as it
/// is stored.
pub fn decode_photo(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let (decoder, orientation) = open(bytes, PHOTO)?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|err| err.to_string())?;
    if !matches!(image::guess_format(bytes), Ok(ImageFormat::WebP)) {
        image.apply_orientation(orientation);
    }
    Ok(image)
}
