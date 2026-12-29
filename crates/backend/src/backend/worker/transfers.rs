//! Attachment downloads: limits, deadlines, progress, staging, and the media folder.

use super::*;

/// The deadline of a download of unknown or small size.
pub(super) const ATTACHMENT_TIMEOUT: Duration = Duration::from_secs(120);

/// The slowest transfer the deadline allows for beyond that: 128 KiB/s, so a
/// 2 GiB video still has over four hours.
pub(super) const ATTACHMENT_SLOWEST_RATE: u64 = 128 * 1024;

/// Publishing bytes is not success until their archive reference has been accepted.
pub(super) fn confirmed_download(
    path: PathBuf,
    saved: crate::archive::Result<bool>,
) -> Result<PathBuf, String> {
    match saved {
        Ok(true) => Ok(path),
        Ok(false) => Err("This attachment is no longer in the archive".to_owned()),
        Err(_) => {
            log::warn!("could not store a downloaded attachment's path");
            Err(
                "Could not record the downloaded file in the archive. The file has been kept"
                    .to_owned(),
            )
        }
    }
}

/// How long a download of `size` bytes may take, re-upload request included.
pub(super) fn attachment_deadline(size: Option<u64>) -> Duration {
    ATTACHMENT_TIMEOUT + Duration::from_secs(size.unwrap_or(0) / ATTACHMENT_SLOWEST_RATE)
}

pub(super) async fn with_attachment_deadline<T>(
    duration: Duration,
    operation: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout(duration, operation)
        .await
        .unwrap_or_else(|_| Err("Download timed out".to_owned()))
}

/// Tells the window how far an attachment transfer has got, and how long the
/// rest should take, at most once per percent: a large file would otherwise
/// send an event for every read.
#[derive(Clone)]
pub(super) struct Progress {
    pub(super) events: std::sync::mpsc::Sender<Event>,
    pub(super) waker: Waker,
    pub(super) event: Arc<dyn Fn(u8, Option<u32>) -> Event + Send + Sync>,
    pub(super) shown: Option<u8>,
    /// When the transfer of this total began, and how much it had then.
    pub(super) start: Option<(Instant, u64, u64)>,
}

impl Progress {
    pub(super) fn new(
        events: std::sync::mpsc::Sender<Event>,
        waker: Waker,
        event: impl Fn(u8, Option<u32>) -> Event + Send + Sync + 'static,
    ) -> Self {
        Self {
            events,
            waker,
            event: Arc::new(event),
            shown: None,
            start: None,
        }
    }

    pub(super) fn report(&mut self, done: u64, total: u64) {
        let Some(percent) = percent(done, total) else {
            return;
        };
        let now = Instant::now();
        // Preparing reports out of a placeholder total; timing starts with the real one.
        let (started, from) = match self.start {
            Some((started, from, known)) if known == total => (started, from),
            _ => {
                self.start = Some((now, done, total));
                (now, done)
            }
        };
        if self.shown != Some(percent) {
            self.shown = Some(percent);
            let left = seconds_left(
                now - started,
                done.saturating_sub(from),
                total - done.min(total),
            );
            let _ = self.events.send((self.event)(percent, left));
            self.waker.wake();
        }
    }
}

/// `done` out of `total` as a whole percent, or nothing for an unknown size.
pub(super) fn percent(done: u64, total: u64) -> Option<u8> {
    (total > 0).then(|| (u128::from(done.min(total)) * 100 / u128::from(total)) as u8)
}

/// How long `rest` bytes take at the pace `moved` took `elapsed`, once a
/// second has passed: earlier the pace is mostly noise.
pub(super) fn seconds_left(elapsed: Duration, moved: u64, rest: u64) -> Option<u32> {
    (elapsed >= Duration::from_secs(1) && moved > 0)
        .then(|| (elapsed.as_secs_f64() * rest as f64 / moved as f64).ceil() as u32)
}

/// A streaming download sink that refuses to grow beyond the attachment limit.
///
/// WhatsApp's declared file length is useful to reject an oversized attachment
/// before connecting, but it is not trusted as the enforcement point.
pub(super) struct LimitedWriter<W> {
    pub(super) inner: W,
    pub(super) limit: u64,
    /// Reports how much of the declared length has arrived.
    pub(super) progress: Option<(Progress, u64)>,
}

impl<W> LimitedWriter<W> {
    pub(super) fn new(inner: W, limit: u64, progress: Option<(Progress, u64)>) -> Self {
        Self {
            inner,
            limit,
            progress,
        }
    }
}

impl<W: Write + Seek> Write for LimitedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let position = self.inner.stream_position()?;
        let remaining = self.limit.saturating_sub(position);
        if bytes.len() as u64 > remaining {
            return Err(io::Error::other(ATTACHMENT_LIMIT_ERROR));
        }
        let written = self.inner.write(bytes)?;
        if let Some((progress, total)) = &mut self.progress {
            progress.report(position + written as u64, *total);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for LimitedWriter<W> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

impl<W: DownloadWriter> DownloadWriter for LimitedWriter<W> {
    fn truncate(&mut self, len: u64) -> io::Result<()> {
        if len > self.limit {
            return Err(io::Error::other(ATTACHMENT_LIMIT_ERROR));
        }
        self.inner.truncate(len)
    }
}

pub(super) fn attachment_is_too_large(size: Option<u64>) -> bool {
    size.is_some_and(|size| size > ATTACHMENT_DOWNLOAD_LIMIT)
}

/// Streams a verified attachment to disk without accepting more than `limit`
/// bytes: 64 MiB for automatic downloads, unlimited for one the reader asked
/// for.
pub(super) async fn download_attachment(
    client: &Client,
    downloadable: &dyn Downloadable,
    dir: &Path,
    path: &Path,
    limit: u64,
) -> Result<PathBuf, String> {
    fetch_attachment(client, downloadable, dir, path, limit, false, None, None).await
}

/// Asks the phone to re-upload media whose download failed with `error`
/// because the server no longer has it, and returns its new direct path.
/// Any other failure comes back as `error`.
pub(super) async fn request_reupload(
    client: &Client,
    chat: &Jid,
    id: &str,
    participant: Option<&Jid>,
    is_from_me: bool,
    media_key: &[u8],
    error: String,
) -> Result<String, String> {
    let expired = ["403", "404", "410"]
        .iter()
        .any(|code| error.contains(code));
    let target = whatsapp_rust::MessageId::new(id)
        .and_then(|id| whatsapp_rust::MessageRef::new(chat, id, participant, is_from_me));
    let (true, Ok(target), Ok(media_key)) = (expired, target, <[u8; 32]>::try_from(media_key))
    else {
        return Err(error);
    };
    let media_key = whatsapp_rust::download::MediaKey::from_bytes(media_key);
    let request = MediaReuploadRequest {
        target,
        media_key: &media_key,
    };
    match client.media_reupload().request(&request).await {
        Ok(MediaRetryResult::Success { direct_path, .. }) => Ok(direct_path),
        Ok(_) => Err("No longer available on WhatsApp's servers".to_owned()),
        // The phone is already fetching another file of this message, such
        // as a sticker's picture while its sound is asked for.
        Err(whatsapp_rust::MediaReuploadError::Conflict(_)) => {
            Err("Still fetching from your phone. Try again in a moment".to_owned())
        }
        Err(_error) => {
            log::info!("media re-upload was not granted");
            Err("No longer available on WhatsApp's servers".to_owned())
        }
    }
}

/// [`download_attachment`], and with `keep_others` a file already at `path`
/// stays: the download takes the first free `name (n).ext` instead, as in
/// the reader's own download folder. `progress` hears how much of a known
/// length has arrived. Returns where the file landed.
#[allow(clippy::too_many_arguments)]
pub(super) async fn fetch_attachment(
    client: &Client,
    downloadable: &dyn Downloadable,
    dir: &Path,
    path: &Path,
    limit: u64,
    keep_others: bool,
    cache: Option<&Path>,
    progress: Option<Progress>,
) -> Result<PathBuf, String> {
    if downloadable.file_length().is_some_and(|size| size > limit) {
        return Err(ATTACHMENT_LIMIT_ERROR.to_owned());
    }
    debug_assert_eq!(path.parent(), Some(dir));
    let (target, temporary, file) = stage_attachment(path, cache).await?;
    let _staged = Staged(temporary.clone());
    let result = client
        .download_to_writer(
            downloadable,
            LimitedWriter::new(file, limit, progress.zip(downloadable.file_length())),
            Default::default(),
        )
        .await;
    match result {
        Ok(writer) => {
            // Close the verified file before publishing it.
            drop(writer);
            // The staging file is removed on the way out if it was not
            // published.
            publish_download(&temporary, &target, keep_others && target == path, cache).await
        }
        Err(error) => {
            let error = error.to_string();
            if error.contains(ATTACHMENT_LIMIT_ERROR) {
                Err(ATTACHMENT_LIMIT_ERROR.to_owned())
            } else {
                Err(error)
            }
        }
    }
}

/// Opens the actual staging file before downloading, trying the cache on local failure.
pub(super) async fn stage_attachment(
    path: &Path,
    cache: Option<&Path>,
) -> Result<(PathBuf, PathBuf, std::fs::File), String> {
    let mut failure = String::new();
    for target in std::iter::once(path).chain(cache.filter(|cache| *cache != path)) {
        let staged = async {
            let dir = target.parent().ok_or("attachment has no parent folder")?;
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|error| error.to_string())?;
            temporary_attachment_file(target)
        }
        .await;
        match staged {
            Ok((temporary, file)) => return Ok((target.to_owned(), temporary, file)),
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

/// A publication failure saves the verified bytes in the cache without another transfer.
pub(super) async fn publish_download(
    temporary: &Path,
    path: &Path,
    keep_others: bool,
    cache: Option<&Path>,
) -> Result<PathBuf, String> {
    let published = if keep_others {
        publish_beside(temporary, path)
            .await
            .map_err(|error| error.to_string())
    } else {
        publish_attachment(temporary, path)
            .await
            .map(|()| path.to_owned())
    };
    match published {
        Ok(landed) => Ok(landed),
        Err(error) => {
            let Some(cache) = cache.filter(|cache| *cache != path) else {
                return Err(error);
            };
            let (_, staging, file) = stage_attachment(cache, None).await?;
            let _staged = Staged(staging.clone());
            drop(file);
            tokio::fs::copy(temporary, &staging)
                .await
                .map_err(|error| error.to_string())?;
            publish_attachment(&staging, cache).await?;
            Ok(cache.to_owned())
        }
    }
}

/// Publishes a complete attachment only after its download has been verified.
pub(super) async fn publish_attachment(temporary: &Path, path: &Path) -> Result<(), String> {
    tokio::fs::rename(temporary, path)
        .await
        .map_err(|error| error.to_string())
}

/// Publishes a complete attachment at `path`, or at the first free
/// `name (n).ext` beside it, never replacing a file already there: the
/// reader's download folder holds their own files too. A hard link claims
/// the name atomically; on a file system without them (FAT, some network
/// shares) an empty file reserves it first.
pub(super) async fn publish_beside(temporary: &Path, path: &Path) -> io::Result<PathBuf> {
    let (temporary, path) = (temporary.to_path_buf(), path.to_path_buf());
    tokio::task::spawn_blocking(move || {
        for candidate in (0..1000).map(|n| numbered_path(&path, n)) {
            match std::fs::hard_link(&temporary, &candidate) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&temporary);
                    return Ok(candidate);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => {}
            }
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(reserved) => {
                    drop(reserved);
                    return match std::fs::rename(&temporary, &candidate) {
                        Ok(()) => Ok(candidate),
                        Err(error) => {
                            let _ = std::fs::remove_file(&candidate);
                            Err(error)
                        }
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("no free file name for the download"))
    })
    .await
    .map_err(io::Error::other)?
}

/// `path` itself for 0, then `name (n).ext`, as file managers number copies.
pub(super) fn numbered_path(path: &Path, n: u32) -> PathBuf {
    if n == 0 {
        return path.to_path_buf();
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("download");
    let numbered = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({n}).{extension}"),
        _ => format!("{name} ({n})"),
    };
    path.with_file_name(numbered)
}

/// A hidden, per-attempt path in the destination directory, so a verified
/// download can replace the cache file atomically.
pub(super) fn temporary_attachment_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("media");
    path.with_file_name(format!(".{name}.{:016x}.part", rand::random::<u64>()))
}

/// Creates an exclusive temporary file, retrying a vanishingly unlikely name
/// collision without ever opening another download's staging file.
pub(super) fn temporary_attachment_file(path: &Path) -> Result<(PathBuf, std::fs::File), String> {
    for _ in 0..8 {
        let temporary = temporary_attachment_path(path);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("Could not create a unique attachment staging file".to_owned())
}

/// Removes a download's staging file when it ends, whichever way that is:
/// published away (the removal then finds nothing), failed, or cancelled by
/// its deadline, which drops the download without running its error path.
/// The download's writer is dropped first, closing the file.
pub(super) struct Staged(pub(super) PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Adds up the files under `dir`, the account's media cache. Downloads still
/// being written (hidden `.part` files) are left out.
pub(crate) fn measure_media(dir: &Path) -> io::Result<crate::model::StorageStats> {
    let mut stats = crate::model::StorageStats::default();
    walk_media(dir, &mut |path, metadata| {
        stats.add(path, metadata.len());
        Ok(())
    })?;
    Ok(stats)
}

/// Deletes the files under `dir`, the account's media cache, leaving the
/// folders and any download still being written.
pub(crate) fn clear_media(dir: &Path) -> io::Result<()> {
    let mut failed = None;
    walk_media(dir, &mut |path, _| {
        if let Err(error) = std::fs::remove_file(path) {
            failed = Some(error);
        }
        Ok(())
    })?;
    failed.map_or(Ok(()), Err)
}

/// Visits every finished file under `dir`, an absent folder being empty.
pub(super) fn walk_media(
    dir: &Path,
    visit: &mut dyn FnMut(&Path, &std::fs::Metadata) -> io::Result<()>,
) -> io::Result<()> {
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let metadata = entry.metadata()?;
            let path = entry.path();
            if metadata.is_dir() {
                folders.push(path);
            } else if metadata.is_file() && !is_staging(&path) {
                visit(&path, &metadata)?;
            }
        }
    }
    Ok(())
}

/// Whether `path` is a download still being written.
pub(super) fn is_staging(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    name.starts_with('.') && name.ends_with(".part")
}

/// Removes incomplete, unreferenced downloads left by an interrupted process.
pub(super) fn discard_attachment_staging(dir: &Path) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(_) => {
            log::warn!("could not list attachment staging files");
            return;
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.')
            && name.ends_with(".part")
            && entry.path().is_file()
            && let Err(_) = std::fs::remove_file(entry.path())
        {
            log::warn!("could not remove incomplete attachment");
        }
    }
}
