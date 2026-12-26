//! Downloads message media and keeps the saved copies in step.

use super::*;

impl Worker {
    /// Reports the measured storage, after a clearing too.
    pub(super) fn storage_measured(
        &mut self,
        stats: Option<crate::model::StorageStats>,
        token: u64,
        cleared: bool,
    ) {
        if cleared {
            // The archive forgets the files that are gone, so they
            // download again instead of drawing as broken.
            self.relocate_media();
        }
        self.emit(Event::StorageStats {
            stats,
            token,
            cleared,
        });
    }

    /// Changes where downloads are saved.
    pub(super) fn set_download_folder(&mut self, folder: Option<PathBuf>) {
        // Interrupted downloads leave hidden staging files behind.
        if let Some(folder) = &folder
            && self.cleaned_download_folders.insert(folder.clone())
        {
            discard_attachment_staging(folder);
            download_folders::discard_staging(folder, &self.dirs.id, self.own.pn.as_deref());
        }
        self.download_folder = folder;
    }
}

impl Worker {
    /// [`confirmed_download`], and a file whose message was deleted or
    /// revoked while it transferred leaves the media cache: nothing would
    /// point at it any more.
    pub(super) fn record_download(
        &self,
        path: std::path::PathBuf,
        saved: crate::archive::Result<bool>,
    ) -> Result<std::path::PathBuf, String> {
        // A forward made here of the same message can hold the same path.
        if matches!(saved, Ok(false)) && matches!(self.archive.file_in_use(&path), Ok(false)) {
            self.drop_cached_media(std::slice::from_ref(&path));
        }
        confirmed_download(path, saved)
    }

    /// Measures the media cache off the runtime, emptying it first when
    /// `clear`, and hands the result back as `Command::StorageMeasured`.
    pub(super) fn measure_storage(&mut self, token: u64, clear: bool) {
        let dir = self.dirs.media_cache_dir();
        let commands = self.commands.clone();
        tokio::task::spawn_blocking(move || {
            if clear && clear_media(&dir).is_err() {
                log::warn!("could not delete every cached attachment");
            }
            let stats = match measure_media(&dir) {
                Ok(stats) => Some(stats),
                Err(_) => {
                    log::warn!("could not measure the attachment cache");
                    None
                }
            };
            let _ = commands.send(Command::StorageMeasured {
                stats,
                token,
                cleared: clear,
            });
        });
    }

    /// The file of this name in the media cache, if the attachment has one.
    pub(super) fn cached_copy(&self, path: &Path) -> Option<PathBuf> {
        let name = path.file_name()?;
        Some(self.dirs.media_cache_dir().join(name)).filter(|copy| copy.exists())
    }

    /// Mends one attachment the reader failed to open, as `relocate_media`
    /// does for all of them at startup. Only the file the archive still names
    /// counts, and only if it is really gone: a newer download stays.
    pub(super) fn attachment_missing(
        &mut self,
        chat: &str,
        id: &str,
        card: Option<usize>,
        path: &Path,
    ) {
        if !self.privacy.ready
            || !matches!(path.try_exists(), Ok(false))
            || !matches!(
                self.archive.message(chat, id),
                Ok(Some(row)) if row.content.place_of_file(path) == Some(card)
            )
        {
            return;
        }
        let copy = self.cached_copy(path);
        if matches!(
            self.archive
                .put_media_path_at(chat, id, card, copy.as_deref()),
            Ok(Some(_))
        ) {
            self.emit_message(chat, id);
        }
    }

    /// Re-derives archived rows from raw protobufs after parser changes. Also
    /// repairs moved attachment paths or clears missing files for redownload.
    pub(super) fn relocate_media(&mut self) {
        let rows = match self.archive.media_paths().and_then(|rows| {
            let mut all: Vec<_> = rows
                .into_iter()
                .map(|(chat, id, path)| (chat, id, None, path))
                .collect();
            all.extend(
                self.archive
                    .carousel_media_paths()?
                    .into_iter()
                    .map(|(chat, id, card, path)| (chat, id, Some(card), path)),
            );
            Ok(all)
        }) {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not list attachments: {error}");
                return;
            }
        };
        // A clip lives only in the cache: one that is gone downloads again.
        for (chat, id, path) in self.archive.motion_paths().unwrap_or_default() {
            if !path.exists() {
                let _ = self.archive.put_motion_path(&chat, &id, None);
            }
        }
        let (mut moved, mut forgotten) = (0, 0);
        for (chat, id, card, path) in rows {
            if path.exists() {
                continue;
            }
            match self.cached_copy(&path) {
                Some(candidate) => {
                    if self
                        .archive
                        .put_media_path_at(&chat, &id, card, Some(&candidate))
                        .is_ok()
                    {
                        moved += 1;
                    }
                }
                None => {
                    if self
                        .archive
                        .put_media_path_at(&chat, &id, card, None)
                        .is_ok()
                    {
                        forgotten += 1;
                    }
                }
            }
        }
        if moved + forgotten > 0 {
            log::info!(
                "attachments: {moved} re-pointed to {}, {forgotten} to fetch again",
                self.dirs.media_cache_dir().display()
            );
        }
    }

    /// New downloads use account/chat folders inside the chosen destination.
    /// An unavailable destination falls back to the cache, so an unplugged
    /// drive does not stop downloads.
    pub(super) fn download_dir(&self, chat: &str) -> PathBuf {
        if let Some(root) = &self.download_folder {
            let chat = self.canonical_str(chat);
            let name = self
                .contact_name(&chat)
                .or_else(|| {
                    self.archive
                        .chat(&chat)
                        .ok()
                        .flatten()
                        .map(|chat| chat.name)
                })
                .unwrap_or_else(|| self.chat_name(&chat, None));
            let account =
                download_folders::account_folder(root, &self.dirs.id, self.own.pn.as_deref());
            let folder = download_folders::chat_folder(&self.archive, &account, &chat, &name);
            if download_folders::create_folder(root, &folder).is_ok() {
                return folder;
            }
            log::warn!("the download folder is unavailable; using the cache");
        }
        self.dirs.media_cache_dir()
    }

    pub(super) fn download(&mut self, chat: ChatId, id: String) {
        self.download_media(chat, id, None, false);
    }

    /// Downloads an attachment. A `manual` one, asked for by the reader, has
    /// no size limit; every download's deadline grows with its size.
    pub(super) fn download_media(
        &mut self,
        chat: ChatId,
        id: String,
        card: Option<usize>,
        manual: bool,
    ) {
        if !self.downloads.insert((chat.clone(), id.clone(), card)) {
            // A click while only the picker is fetching it: the picker's
            // download skips the re-upload, so remember to ask if it fails.
            let key = (chat, id);
            if card.is_none() && self.picker.downloads.contains(&key) {
                self.picker.clicked.insert(key);
            }
            return;
        }
        let Some(client) = self.client.clone() else {
            self.downloaded(
                chat,
                id,
                card,
                Err(crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned()),
            );
            return;
        };
        let raw = self.archive.raw(&chat, &id).ok().flatten();
        let Some(message) = raw.and_then(|raw| wa::Message::decode_from_slice(&raw).ok()) else {
            self.downloaded(
                chat,
                id,
                card,
                Err(
                    crate::i18n::gettext(self.locale, "Attachment download keys are missing")
                        .into_owned(),
                ),
            );
            return;
        };
        let original = message.base_message();
        let Some(base) = crate::messages::interactive::download_base(original, card) else {
            self.downloaded(
                chat,
                id,
                card,
                Err(
                    crate::i18n::gettext(self.locale, "This card has no downloadable image")
                        .into_owned(),
                ),
            );
            return;
        };
        let (downloadable, mime, file_name): (Box<dyn Downloadable>, String, Option<String>) =
            if let Some(image) = base.image_message.as_option() {
                (
                    Box::new(image.clone()),
                    image.mimetype.clone().unwrap_or_default(),
                    None,
                )
            } else if let Some(video) = base
                .video_message
                .as_option()
                .or(base.ptv_message.as_option())
            {
                (
                    Box::new(video.clone()),
                    video.mimetype.clone().unwrap_or_default(),
                    None,
                )
            } else if let Some(audio) = base.audio_message.as_option() {
                (
                    Box::new(audio.clone()),
                    audio.mimetype.clone().unwrap_or_default(),
                    None,
                )
            } else if let Some(document) = base.document_message.as_option() {
                (
                    Box::new(document.clone()),
                    document.mimetype.clone().unwrap_or_default(),
                    document.file_name.clone(),
                )
            } else if let Some(sticker) = sticker_of(&base) {
                (
                    Box::new(sticker.clone()),
                    if base.lottie_sticker_message.is_set() || sticker.is_lottie == Some(true) {
                        "application/was".to_owned()
                    } else {
                        sticker.mimetype.clone().unwrap_or_default()
                    },
                    None,
                )
            } else {
                self.downloaded(
                    chat,
                    id,
                    card,
                    Err(
                        crate::i18n::gettext(self.locale, "This message has no downloadable file")
                            .into_owned(),
                    ),
                );
                return;
            };
        if !manual && attachment_is_too_large(downloadable.file_length()) {
            self.downloaded(chat, id, card, Err(ATTACHMENT_LIMIT_ERROR.to_owned()));
            return;
        }
        let limit = if manual {
            u64::MAX
        } else {
            ATTACHMENT_DOWNLOAD_LIMIT
        };
        let deadline = attachment_deadline(downloadable.file_length());
        // Keep metadata needed for one media re-upload request and retry.
        let media_key = base
            .image_message
            .as_option()
            .and_then(|media| media.media_key.clone())
            .or_else(|| {
                base.video_message
                    .as_option()
                    .or(base.ptv_message.as_option())
                    .and_then(|media| media.media_key.clone())
            })
            .or_else(|| {
                base.audio_message
                    .as_option()
                    .and_then(|media| media.media_key.clone())
            })
            .or_else(|| {
                base.document_message
                    .as_option()
                    .and_then(|media| media.media_key.clone())
            })
            .or_else(|| sticker_of(&base).and_then(|media| media.media_key.clone()))
            .unwrap_or_default();
        // A sticker only the picker wanted is not worth a re-upload request:
        // the picker fetches in the background, and each request counts
        // toward the server's rate limit (#405). A click on its bubble asks.
        let reupload = !self.picker.downloads.contains(&(chat.clone(), id.clone()));
        let jid = Self::jid_of(&chat);
        let row = self.archive.message(&chat, &id).ok().flatten();
        let is_from_me = row.as_ref().is_some_and(|row| row.from_me);
        let participant = match (&jid, &row) {
            (Some(jid), Some(row)) if jid.is_group() => Self::jid_of(&row.sender),
            _ => None,
        };
        let mut fresh_base = base;
        let mut refreshed = move |direct: String| -> Option<Box<dyn Downloadable>> {
            if let Some(media) = fresh_base.image_message.as_option_mut() {
                media.direct_path = Some(direct);
                media.url = None;
                return Some(Box::new(media.clone()));
            }
            if let Some(media) = fresh_base
                .video_message
                .as_option_mut()
                .or(fresh_base.ptv_message.as_option_mut())
            {
                media.direct_path = Some(direct);
                media.url = None;
                return Some(Box::new(media.clone()));
            }
            if let Some(media) = fresh_base.audio_message.as_option_mut() {
                media.direct_path = Some(direct);
                media.url = None;
                return Some(Box::new(media.clone()));
            }
            if let Some(media) = fresh_base.document_message.as_option_mut() {
                media.direct_path = Some(direct);
                media.url = None;
                return Some(Box::new(media.clone()));
            }
            if let Some(media) = fresh_base.sticker_message.as_option_mut() {
                media.direct_path = Some(direct);
                media.url = None;
                return Some(Box::new(media.clone()));
            }
            if let Some(media) = [
                &mut fresh_base.lottie_sticker_message,
                &mut fresh_base.audio_sticker_message,
            ]
            .into_iter()
            .find_map(|wrapper| {
                wrapper
                    .as_option_mut()?
                    .message
                    .as_option_mut()?
                    .sticker_message
                    .as_option_mut()
            }) {
                media.direct_path = Some(direct);
                media.url = None;
                return Some(Box::new(media.clone()));
            }
            None
        };
        let dir = self.download_dir(&chat);
        let cache = self.dirs.media_cache_dir();
        // In the reader's own folder a document keeps the name it was sent
        // with (#363); the cache keeps names unique by message.
        let own_folder = dir != self.dirs.media_cache_dir();
        let commands = self.commands.clone();
        // A card's picture is small and has no ring of its own.
        let progress = card.is_none().then(|| {
            let (chat, message) = (chat.clone(), id.clone());
            Progress::new(
                self.events.clone(),
                self.waker.clone(),
                move |percent, _| Event::DownloadProgress {
                    chat: chat.clone(),
                    message: message.clone(),
                    percent,
                },
            )
        });
        tokio::spawn(async move {
            let slot = card.map(|index| format!("card-{index}"));
            let unnamed = |dir: &Path| {
                slot_media_path(
                    dir,
                    &chat,
                    &id,
                    slot.as_deref(),
                    &mime,
                    file_name.as_deref(),
                )
            };
            let cache_path = unnamed(&cache);
            let named = file_name
                .as_deref()
                .filter(|_| own_folder)
                .and_then(|name| named_media_path(&dir, &mime, name));
            let keep_others = named.is_some();
            let path = named.unwrap_or_else(|| unnamed(&dir));
            let result = with_attachment_deadline(deadline, async {
                match fetch_attachment(
                    &client,
                    &*downloadable,
                    &dir,
                    &path,
                    limit,
                    keep_others,
                    Some(&cache_path),
                    progress.clone(),
                )
                .await
                {
                    Ok(path) => Ok(path),
                    Err(error) => {
                        let text = error.to_string();
                        let Some(jid) = jid.as_ref().filter(|_| reupload) else {
                            return Err(text);
                        };
                        let direct_path = request_reupload(
                            &client,
                            jid,
                            &id,
                            participant.as_ref(),
                            is_from_me,
                            &media_key,
                            text.clone(),
                        )
                        .await?;
                        match refreshed(direct_path) {
                            Some(again) => {
                                fetch_attachment(
                                    &client,
                                    &*again,
                                    &dir,
                                    &path,
                                    limit,
                                    keep_others,
                                    Some(&cache_path),
                                    progress,
                                )
                                .await
                            }
                            None => Err(text),
                        }
                    }
                }
            })
            .await;
            let _ = commands.send(Command::Downloaded {
                card,
                chat,
                id,
                result,
            });
        });
    }

    /// Keeps a motion photo's clip for its photo, which may not be here yet.
    pub(super) fn file_motion_clip(&mut self, chat: &str, parent: &str, sender: &str, clip: &[u8]) {
        match self.archive.put_motion_clip(chat, parent, sender, clip) {
            Ok(true) => self.emit_message(chat, parent),
            Ok(false) => {}
            Err(error) => log::warn!("could not store a motion clip: {error}"),
        }
    }

    /// Downloads a motion photo's clip or an audio sticker's sound into the
    /// cache. It is fetched like any attachment: verified, under the size
    /// limit, and within the deadline.
    pub(super) fn download_motion(&mut self, chat: ChatId, id: String) {
        let clip = self.archive.motion_clip(&chat, &id).ok().flatten();
        let video = clip
            .and_then(|raw| wa::Message::decode_from_slice(&raw).ok())
            .and_then(|message| message.video_message.into_option())
            .map(|video| {
                let size = video.file_length;
                (
                    Box::new(video) as Box<dyn Downloadable + Send>,
                    size,
                    "motion",
                    "video/mp4".to_owned(),
                    None,
                )
            })
            .or_else(|| {
                let raw = self.archive.raw(&chat, &id).ok().flatten()?;
                let message = wa::Message::decode_from_slice(&raw).ok()?;
                let audio = sticker_audio_of(message.base_message())?.clone();
                let mime = audio
                    .mimetype
                    .clone()
                    .unwrap_or_else(|| "audio/ogg".to_owned());
                let size = audio.file_length;
                Some((
                    Box::new(audio.clone()) as Box<dyn Downloadable + Send>,
                    size,
                    "audio",
                    mime,
                    Some(audio),
                ))
            });
        let (client, (video, size, suffix, mime, sound)) = match (self.client.clone(), video) {
            (Some(client), Some(video)) if !attachment_is_too_large(video.1) => (client, video),
            (client, video) => {
                let locale = self.locale;
                let error = match (client, video) {
                    (None, _) => crate::i18n::gettext(locale, "Not connected to WhatsApp"),
                    (_, None) => crate::i18n::gettext(locale, "The clip has not arrived"),
                    _ => std::borrow::Cow::Owned(attachment_limit_text(locale)),
                }
                .into_owned();
                self.emit(Event::Motion {
                    chat,
                    message: id,
                    result: Err(error),
                });
                return;
            }
        };
        // An expired sound asks the phone for a fresh copy, as attachments do.
        let jid = Self::jid_of(&chat);
        let row = self.archive.message(&chat, &id).ok().flatten();
        let is_from_me = row.as_ref().is_some_and(|row| row.from_me);
        let participant = match (&jid, &row) {
            (Some(jid), Some(row)) if jid.is_group() => Self::jid_of(&row.sender),
            _ => None,
        };
        let dir = self.dirs.media_cache_dir();
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let path = derived_media_path(&dir, &chat, &id, suffix, &mime);
            let result = with_attachment_deadline(attachment_deadline(size), async {
                let error = match download_attachment(
                    &client,
                    &*video,
                    &dir,
                    &path,
                    ATTACHMENT_DOWNLOAD_LIMIT,
                )
                .await
                {
                    Ok(path) => return Ok(path),
                    Err(error) => error,
                };
                let (Some(jid), Some(mut audio)) = (jid, sound) else {
                    return Err(error);
                };
                let media_key = audio.media_key.clone().unwrap_or_default();
                audio.direct_path = Some(
                    request_reupload(
                        &client,
                        &jid,
                        &id,
                        participant.as_ref(),
                        is_from_me,
                        &media_key,
                        error,
                    )
                    .await?,
                );
                audio.url = None;
                download_attachment(&client, &audio, &dir, &path, ATTACHMENT_DOWNLOAD_LIMIT).await
            })
            .await;
            let _ = commands.send(Command::MotionDownloaded { chat, id, result });
        });
    }

    /// Files the result and releases any picker request that started it.
    pub(super) fn downloaded(
        &mut self,
        chat: ChatId,
        id: String,
        card: Option<usize>,
        result: Result<PathBuf, String>,
    ) {
        self.downloads.remove(&(chat.clone(), id.clone(), card));
        let key = (chat.clone(), id.clone());
        let for_picker = self.picker.downloads.remove(&key);
        let clicked = self.picker.clicked.remove(&key);
        let retried = self.picker.retried.remove(&key);
        if for_picker && let Err(error) = &result {
            if sticker_pace::rate_limited(error) {
                log::warn!("sticker downloads paused: the server asked to slow down");
                self.picker.pace.limited(Instant::now());
                self.picker.resume = true;
                if clicked {
                    // Still wanted when the picker asks again after the pause.
                    self.picker.clicked.insert(key);
                }
            } else if clicked {
                // Asked for in its chat meanwhile: try again as that click,
                // which may ask the phone to re-upload it.
                self.picker.retried.insert(key);
                self.download(chat, id);
                self.fetch_missing_stickers();
                return;
            } else {
                self.picker.downloads_failed.insert(key);
            }
        }
        let transferred = result.is_ok();
        let result = result.and_then(|path| {
            let saved = self
                .archive
                .put_media_path_at(&chat, &id, card, Some(&path))
                .map(|message| message.is_some());
            self.record_download(path, saved)
        });
        if for_picker && transferred && result.is_err() {
            // A local write failure must not schedule a phone retry or another
            // automatic transfer of a file which has already arrived.
            self.picker
                .downloads_failed
                .insert((chat.clone(), id.clone()));
        }
        let result = result.map_err(|error| failure_text(self.locale, &error));
        let result_ok = result.is_ok();
        self.emit(Event::Media {
            card,
            chat,
            message: id,
            result,
        });
        if retried && !for_picker && result_ok {
            self.emit_stickers();
        }
        if for_picker {
            // The next missing ones take the freed places.
            self.fetch_missing_stickers();
            self.picker_sticker_settled(result_ok);
        }
    }
}

impl Worker {
    /// Files a downloaded motion clip and shows it.
    pub(super) fn motion_downloaded(
        &mut self,
        chat: ChatId,
        id: String,
        result: Result<PathBuf, String>,
    ) {
        let result = result
            .and_then(|path| {
                let saved = self.archive.put_motion_path(&chat, &id, Some(&path));
                self.record_download(path, saved)
            })
            .map_err(|error| failure_text(self.locale, &error));
        self.emit(Event::Motion {
            chat,
            message: id,
            result,
        });
    }
}
