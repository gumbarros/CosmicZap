//! The chat wallpaper: a colour, the default doodles over it, or an image of
//! the reader's own in place of both.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use crate::theme::Color32;
use image::RgbaImage;

/// The default doodle tile, drawn from Lucide icons (ISC, see
/// `assets/icons/LICENSE.txt`). It is embedded so the wallpaper works offline
/// and does not depend on a third-party request at runtime.
pub const DEFAULT_SVG: &[u8] = include_bytes!("../../../assets/wallpaper.svg");

/// The longest side a wallpaper image keeps, which bounds its texture to about
/// 26 MB even for a square picture while staying sharp on a 1440p display.
pub const MAX_SIDE: u32 = 2560;

/// The extensions a copied wallpaper image may have.
const EXTENSIONS: [&str; 4] = ["jpg", "png", "webp", "gif"];

/// What the conversation shows behind its bubbles.
#[derive(Clone)]
pub struct Look {
    /// The background colour, with the Theme choice already resolved.
    pub color: Color32,
    /// Whether the doodles are drawn over the colour.
    pub doodles: bool,
    /// A decoded image of the reader's, which wins over colour and doodles.
    pub image: Option<Ready>,
}

/// How far a doodle line's luma stands below a light background, as in
/// WhatsApp Web's default light wallpaper: its beige doodle tile (ink
/// rgb(156, 105, 72)) at opacity 0.1 over #F5F1EB.
const DARK_INK_STEP: f32 = 12.8;
/// How far a doodle line's luma stands above a dark background, as in
/// WhatsApp Web's default dark wallpaper: its white doodle tile at opacity
/// 0.06 over #161717.
const LIGHT_INK_STEP: f32 = 14.0;

/// The doodles' tint over `background`: whichever of near-black or white
/// stands further from it, as opaque as it takes to differ from the
/// background by WhatsApp's own step. Any theme colour then shows the doodles
/// as faintly as WhatsApp's default wallpapers do, mid-tones included.
pub fn doodle_ink(background: Color32) -> Color32 {
    const DARK_INK: u8 = 30;
    const LIGHT_INK: u8 = 255;
    let luma = 0.2126 * f32::from(background.r())
        + 0.7152 * f32::from(background.g())
        + 0.0722 * f32::from(background.b());
    let (ink, step) = if luma - f32::from(DARK_INK) > f32::from(LIGHT_INK) - luma {
        (DARK_INK, -DARK_INK_STEP)
    } else {
        (LIGHT_INK, LIGHT_INK_STEP)
    };
    // The ink chosen is always the further one, at least half of 225 away,
    // so the alpha stays under a tenth.
    let ideal = step / (f32::from(ink) - luma) * 255.0;
    // Round the premultiplied tint to the neighbouring alpha that draws
    // closest to the desired step.
    let tint = |alpha: f32| Color32::from_rgba_unmultiplied(ink, ink, ink, alpha as u8);
    let drawn = |tint: Color32| f32::from(tint.r()) - f32::from(tint.a()) / 255.0 * luma;
    let (lower, upper) = (tint(ideal.floor()), tint(ideal.ceil()));
    if (drawn(lower) - step).abs() <= (drawn(upper) - step).abs() {
        lower
    } else {
        upper
    }
}

#[cfg(test)]
fn rasterize() -> Option<RgbaImage> {
    // The source uses currentColor. Render a white mask once, then use the
    // painter tint to adapt the line colour and opacity to the active theme.
    let source = String::from_utf8_lossy(DEFAULT_SVG).replace("currentColor", "#ffffff");
    let tree = resvg::usvg::Tree::from_data(
        source.as_bytes(),
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .ok()?;
    let size = tree.size();
    let width = size.width().round() as u32;
    let height = size.height().round() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect::<Vec<u8>>();
    RgbaImage::from_raw(width, height, rgba)
}

/// The custom wallpaper, decoded off the interface thread. A damaged or
/// missing file leaves the background colour in place until the setting
/// changes. Each request receives on its own channel so a replaced file's
/// result cannot take the place of the new one.
#[derive(Default)]
pub struct CustomImage {
    path: Option<PathBuf>,
    image: Option<Ready>,
    pending: Option<mpsc::Receiver<Result<RgbaImage, String>>>,
}

/// Decoded wallpaper pixels shared by the conversation and settings preview.
#[derive(Clone)]
pub struct Ready {
    pub pixels: Arc<RgbaImage>,
}

impl CustomImage {
    /// Follows the setting and collects the current request when it has finished.
    pub fn sync(&mut self, wanted: Option<&Path>, waker: &crate::backend::Waker) {
        if self.path.as_deref() != wanted {
            self.path = wanted.map(Path::to_path_buf);
            self.image = None;
            self.pending = None;
            if let Some(path) = self.path.clone() {
                let (sender, receiver) = mpsc::channel();
                let waker = waker.clone();
                let started = std::thread::Builder::new()
                    .name("wallpaper-image".into())
                    .spawn(move || {
                        let _ = sender.send(decode(&path));
                        waker.wake();
                    });
                match started {
                    Ok(_) => self.pending = Some(receiver),
                    Err(error) => log::debug!("could not start decoding the wallpaper: {error}"),
                }
            }
        }
        let Some(pending) = &self.pending else {
            return;
        };
        match pending.try_recv() {
            Ok(Ok(image)) => {
                self.image = Some(Ready {
                    pixels: Arc::new(image),
                });
                self.pending = None;
            }
            Ok(Err(error)) => {
                log::debug!("wallpaper image is not shown: {error}");
                self.pending = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
        }
    }

    /// Decodes again on the next sync, for a file copied over the old name.
    pub fn reload(&mut self) {
        self.path = None;
        self.image = None;
        self.pending = None;
    }

    pub fn ready(&self) -> Option<Ready> {
        self.image.clone()
    }

    /// Shows `image` for `path` at once, for demos and tests.
    #[cfg(any(test, feature = "demo"))]
    pub fn show_now(&mut self, path: &Path, image: RgbaImage) {
        self.path = Some(path.to_path_buf());
        self.image = Some(Ready {
            pixels: Arc::new(image),
        });
        self.pending = None;
    }
}

/// Reads an image for display, no larger than [`MAX_SIDE`].
pub fn decode(path: &Path) -> Result<RgbaImage, String> {
    let decoded = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|error| error.to_string())?
        .decode()
        .map_err(|error| error.to_string())?;
    Ok(bounded(decoded).to_rgba8())
}

fn bounded(image: image::DynamicImage) -> image::DynamicImage {
    if image.width().max(image.height()) > MAX_SIDE {
        image.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
    } else {
        image
    }
}

/// Copies a chosen image to CosmicZap's own `wallpaper.<ext>`, so the original
/// may move or go. An image larger than [`MAX_SIDE`] is scaled down first and
/// stored as JPEG, or PNG when it has transparency; a smaller one is copied as
/// it is. Earlier copies are removed once the new one is in place.
pub fn import(source: &Path, state: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(source).map_err(|error| error.to_string())?;
    let format = image::guess_format(&bytes).map_err(|_| "not an image".to_owned())?;
    let decoded =
        image::load_from_memory_with_format(&bytes, format).map_err(|error| error.to_string())?;
    let (contents, extension) = if decoded.width().max(decoded.height()) > MAX_SIDE {
        encode(&bounded(decoded))?
    } else {
        let extension = match format {
            image::ImageFormat::Jpeg => "jpg",
            image::ImageFormat::Png => "png",
            image::ImageFormat::WebP => "webp",
            image::ImageFormat::Gif => "gif",
            _ => return Err("unsupported image format".to_owned()),
        };
        (bytes, extension)
    };
    let target = state.join(format!("wallpaper.{extension}"));
    fastframe_file::write(&target, contents).map_err(|error| error.to_string())?;
    for other in EXTENSIONS.into_iter().filter(|other| *other != extension) {
        let _ = std::fs::remove_file(state.join(format!("wallpaper.{other}")));
    }
    Ok(target)
}

fn encode(image: &image::DynamicImage) -> Result<(Vec<u8>, &'static str), String> {
    let mut contents = Vec::new();
    let extension = if image.color().has_alpha() {
        image
            .write_to(
                &mut std::io::Cursor::new(&mut contents),
                image::ImageFormat::Png,
            )
            .map_err(|error| error.to_string())?;
        "png"
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut contents, 90)
            .encode_image(&image.to_rgb8())
            .map_err(|error| error.to_string())?;
        "jpg"
    };
    Ok((contents, extension))
}

/// Deletes CosmicZap's copy of the wallpaper image, whatever its extension.
pub fn remove(state: &Path) {
    for extension in EXTENSIONS {
        match std::fs::remove_file(state.join(format!("wallpaper.{extension}"))) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => log::debug!("could not delete the wallpaper image: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppDirs;

    #[test]
    fn default_tile_keeps_its_intrinsic_dimensions() {
        let image = rasterize().expect("default wallpaper SVG renders");
        assert_eq!(image.dimensions(), (374, 666));
        assert!(image.pixels().any(|pixel| pixel.0[3] != 0));
    }

    fn luma(r: f32, g: f32, b: f32) -> f32 {
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// How far a doodle line's luma moves from `background` once its tint is
    /// blended over it in premultiplied sRGB.
    fn doodle_step(background: Color32) -> f32 {
        let tint = doodle_ink(background);
        let alpha = f32::from(tint.a()) / 255.0;
        let over = |channel: u8, tint: u8| f32::from(tint) + f32::from(channel) * (1.0 - alpha);
        let before = luma(
            f32::from(background.r()),
            f32::from(background.g()),
            f32::from(background.b()),
        );
        let after = luma(
            over(background.r(), tint.r()),
            over(background.g(), tint.g()),
            over(background.b(), tint.b()),
        );
        after - before
    }

    #[test]
    fn doodles_show_equally_faintly_on_every_background() {
        for level in 0..=255u8 {
            for background in [
                Color32::from_rgb(level, level, level),
                Color32::from_rgb(level, 0, 0),
                Color32::from_rgb(0, level, level / 2),
            ] {
                let step = doodle_step(background);
                // Dark lines on light colours, light lines on dark ones, each
                // within the half step of alpha a byte cannot resolve.
                let light = luma(
                    f32::from(background.r()),
                    f32::from(background.g()),
                    f32::from(background.b()),
                ) > 142.5;
                let wanted = if light {
                    -DARK_INK_STEP
                } else {
                    LIGHT_INK_STEP
                };
                assert!(
                    (step - wanted).abs() <= 0.5,
                    "doodles on {background:?} move luma by {step}, not {wanted}"
                );
            }
        }
    }

    #[test]
    fn doodles_match_whatsapp_webs_default_wallpapers() {
        // WhatsApp Web's own defaults, from its doodle tiles and the opacity
        // its WAWebWallpaper module gives them: its white tile at 0.06 moves
        // luma by +13.9 over #161717 (+14.2 over the earlier #0B141A, our
        // dark theme's), its beige tile (ink rgb(156, 105, 72)) at 0.1 by
        // -12.8 over #F5F1EB.
        let close = |background: Color32, whatsapp: f32| {
            let step = doodle_step(background);
            assert!(
                (step - whatsapp).abs() <= 0.5,
                "doodles on {background:?} move luma by {step}, WhatsApp's by {whatsapp}"
            );
        };
        close(Color32::from_rgb(0x16, 0x17, 0x17), 13.9);
        close(Color32::from_rgb(0x0b, 0x14, 0x1a), 14.2);
        close(Color32::from_rgb(0xf5, 0xf1, 0xeb), -12.8);
        // Our light theme keeps WhatsApp's earlier #EFEAE2, at the same step.
        close(Color32::from_rgb(0xef, 0xea, 0xe2), -12.8);
        assert_eq!(ink_alpha(doodle_ink(Color32::from_rgb(22, 23, 23))), 15);
        assert_eq!(ink_alpha(doodle_ink(Color32::from_rgb(11, 20, 26))), 15);
        assert_eq!(ink_alpha(doodle_ink(Color32::from_rgb(245, 241, 235))), 16);
        assert_eq!(ink_alpha(doodle_ink(Color32::from_rgb(239, 234, 226))), 16);
    }

    fn ink_alpha(ink: Color32) -> u8 {
        ink.to_srgba_unmultiplied()[3]
    }

    fn write_image(path: &Path, width: u32, height: u32) {
        let image = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        image.save(path).unwrap();
    }

    #[test]
    fn a_chosen_image_is_copied_scaled_and_removed() {
        let root = tempfile::tempdir().unwrap();
        let dirs = AppDirs::under(&root.path().join("app"));
        let chosen = root.path().join("holiday.png");
        write_image(&chosen, 64, 32);

        let small = import(&chosen, &dirs.state).unwrap();
        assert_eq!(small, dirs.wallpaper_file("png"));
        assert_eq!(
            std::fs::read(&small).unwrap(),
            std::fs::read(&chosen).unwrap()
        );
        assert_eq!(decode(&small).unwrap().dimensions(), (64, 32));
        assert!(chosen.exists(), "the original stays where it was");

        // A large photo is scaled to the bound, keeps its shape, and
        // replaces the earlier copy.
        let large = root.path().join("panorama.jpg");
        write_image(&large, 4000, 1000);
        let copy = import(&large, &dirs.state).unwrap();
        assert_eq!(copy, dirs.wallpaper_file("jpg"));
        assert!(!small.exists(), "the earlier copy is gone");
        let (width, height) = image::image_dimensions(&copy).unwrap();
        assert_eq!((width, height), (MAX_SIDE, 640));
        assert_eq!(decode(&copy).unwrap().dimensions(), (2560, 640));

        // Something that is not an image is refused and the copy survives.
        let text = root.path().join("notes.png");
        std::fs::write(&text, "not a picture").unwrap();
        assert!(import(&text, &dirs.state).is_err());
        assert!(copy.exists());

        remove(&dirs.state);
        assert!(!copy.exists());
        assert!(
            std::fs::read_dir(&dirs.state).unwrap().next().is_none(),
            "nothing is left behind"
        );
        remove(&dirs.state);
    }

    #[test]
    fn a_missing_or_damaged_image_falls_back_to_the_colour() {
        let root = tempfile::tempdir().unwrap();
        let damaged = root.path().join("wallpaper.png");
        std::fs::write(&damaged, "damaged").unwrap();
        let waker = crate::backend::Waker::default();
        for path in [damaged, root.path().join("missing.jpg")] {
            let mut custom = CustomImage::default();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            custom.sync(Some(&path), &waker);
            while custom.pending.is_some() && std::time::Instant::now() < deadline {
                std::thread::yield_now();
                custom.sync(Some(&path), &waker);
            }
            assert!(custom.pending.is_none());
            assert!(custom.ready().is_none());
        }
    }

    #[test]
    fn the_image_follows_the_setting() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("wallpaper.png");
        write_image(&path, 20, 10);
        let waker = crate::backend::Waker::default();
        let mut custom = CustomImage::default();
        let settle = |custom: &mut CustomImage| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            custom.sync(Some(&path), &waker);
            while custom.pending.is_some() && std::time::Instant::now() < deadline {
                std::thread::yield_now();
                custom.sync(Some(&path), &waker);
            }
        };
        settle(&mut custom);
        let first = custom.ready().expect("decoded");
        assert_eq!(first.pixels.dimensions(), (20, 10));
        assert!(Arc::ptr_eq(&first.pixels, &custom.ready().unwrap().pixels));

        write_image(&path, 30, 10);
        custom.reload();
        settle(&mut custom);
        let next = custom.ready().expect("reloaded");
        assert_eq!(next.pixels.dimensions(), (30, 10));
        assert!(!Arc::ptr_eq(&first.pixels, &next.pixels));

        custom.sync(None, &waker);
        assert!(custom.ready().is_none());
    }
}
