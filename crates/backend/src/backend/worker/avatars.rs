//! Profile pictures: lookups, downloads, retries, and the local cache.

use super::*;

/// Profile-picture cache lifetime.
pub(super) const AVATAR_FRESH: Duration = Duration::from_secs(24 * 60 * 60);

/// WhatsApp's profile pictures are 640 pixels square.
pub(super) const PROFILE_PICTURE_SIDE: u32 = 640;

/// A profile-picture lookup waiting for the connection, and how it must be
/// retried.
#[derive(Clone, Copy, Default)]
pub(super) struct PendingAvatar {
    /// Failures since the picture was last asked for.
    pub(super) attempts: u32,
    /// Whether the lookup must ask WhatsApp even for a fresh cached copy.
    pub(super) force: bool,
}

/// Downloads a picture through the proxy settings into the avatar cache.
/// The picture already on disk, however old. An empty file stands for a
/// person known to have none.
pub(super) fn last_avatar(path: &Path) -> Option<PathBuf> {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.len() > 0)
        .then(|| path.to_path_buf())
}

/// Whether a profile picture's cached copy must be looked up again. An
/// unknown age is due, as a forced lookup always is.
pub(super) fn avatar_lookup_due(age: Option<Duration>, force: bool) -> bool {
    force || age.is_none_or(|age| age >= AVATAR_FRESH)
}

pub(super) async fn download_avatar(url: String, path: PathBuf) -> Result<(PathBuf, bool), String> {
    let bytes = tokio::task::spawn_blocking(move || {
        crate::proxy::agent()
            .get(&url)
            .call()
            .and_then(|mut response| response.body_mut().read_to_vec())
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    let changed = store_avatar(&path, &bytes).await?;
    Ok((path, changed))
}

/// Stores a downloaded picture, reporting whether the file changed. Matching
/// bytes leave the file untouched and only refresh its timestamp, so a newer
/// picture written meanwhile is not overwritten and stays marked as changed.
pub(super) async fn store_avatar(path: &std::path::Path, bytes: &[u8]) -> Result<bool, String> {
    let changed = tokio::fs::read(path).await.ok().as_deref() != Some(bytes);
    if changed {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| error.to_string())?;
        }
        tokio::fs::write(path, bytes)
            .await
            .map_err(|error| error.to_string())?;
    } else {
        let path = path.to_owned();
        tokio::task::spawn_blocking(move || {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(std::time::SystemTime::now()))
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())??;
    }
    Ok(changed)
}

/// Crops a picture file to a centred square and encodes it at the size
/// WhatsApp uses for profile and group pictures.
pub(super) fn profile_picture_jpeg(path: &std::path::Path) -> Result<Vec<u8>, String> {
    square_picture_jpeg(&image::open(path).map_err(|error| error.to_string())?)
}

/// Crops a picture to a centred square, scales it down to 640 pixels (a
/// smaller one keeps its size), and encodes it as JPEG.
pub(super) fn square_picture_jpeg(image: &image::DynamicImage) -> Result<Vec<u8>, String> {
    let side = image.width().min(image.height());
    let square = image.crop_imm(
        (image.width() - side) / 2,
        (image.height() - side) / 2,
        side,
        side,
    );
    let size = side.min(PROFILE_PICTURE_SIDE);
    let resized = square.resize_exact(size, size, image::imageops::FilterType::Lanczos3);
    encode_jpeg(&resized, 85)
}
