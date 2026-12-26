//! The sticker picker's shelves and their downloads.

use super::*;

/// Downloads behind the sticker picker's shelves.
#[derive(Default)]
pub(super) struct StickerPicker {
    /// Active recent-sticker downloads by hash.
    pub(super) fetches: HashSet<String>,
    /// Active chat-sticker downloads by chat and message id.
    pub(super) downloads: HashSet<(ChatId, String)>,
    /// Content hashes of the stickers last listed in Recent, by file.
    pub(super) recent_hashes: HashMap<PathBuf, String>,
    /// Sticker emojis by file, with the size and time they were read at.
    pub(super) emoji_cache: HashMap<PathBuf, EmojiStamp>,
    /// Favorites waiting for their turn, and the pause the server asked for.
    pub(super) pace: sticker_pace::Pace,
    /// Recent stickers whose download failed this session, not asked again.
    pub(super) failed: HashSet<String>,
    /// Chat stickers whose picker download failed this session, not asked
    /// again.
    pub(super) downloads_failed: HashSet<(ChatId, String)>,
    /// The server paused picker downloads with some left to fetch; the tick
    /// fetches them once the pause is over.
    pub(super) resume: bool,
    /// Chat stickers clicked while a picker download of theirs was in
    /// flight, downloaded again, re-upload and all, if that one fails.
    pub(super) clicked: HashSet<(ChatId, String)>,
    /// Those clicked stickers downloading again; one that arrives refreshes
    /// the picker's shelves, as a picker download would.
    pub(super) retried: HashSet<(ChatId, String)>,
    /// Picker stickers that arrived since the shelves were last sent.
    pub(super) arrivals: usize,
}

/// Favorite stickers on their way to and from the phone.
pub(super) struct FavoriteStickers {
    /// Favorite stickers being fetched from the phone's list, by hash.
    pub(super) fetches: HashSet<String>,
    /// Whether favorite changes are on their way to the phone.
    pub(super) pushing: bool,
    /// More favorite changes arrived while a push was running.
    pub(super) again: bool,
    /// The phone's favorites from before CosmicZap followed them were replayed.
    pub(super) recovered: bool,
    /// That replay is running.
    pub(super) recovering: bool,
}

impl Worker {
    /// Imports the sticker pack a Signal link names.
    pub(super) fn import_sticker_url(&mut self, url: String) {
        let commands = self.commands.clone();
        let packs = self.packs_dir();
        tokio::task::spawn_blocking(move || {
            let result = super::super::sticker_import::import_signal_pack(&url, &packs);
            let _ = commands.send(Command::StickerPackImported { result });
        });
    }

    /// Asks for a sticker pack file and imports it.
    pub(super) fn pick_sticker_archive(&mut self) {
        let commands = self.commands.clone();
        let packs = self.packs_dir();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            let result = match rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Add a sticker pack"))
                .add_filter(
                    crate::i18n::gettext(locale, "Sticker packs"),
                    &["wastickers", "zip"],
                )
                .pick_file()
            {
                Some(path) => super::super::sticker_import::import_archive(&path, &packs),
                // Ignore file-picker cancellation.
                None => Err(String::new()),
            };
            let _ = commands.send(Command::StickerPackImported { result });
        });
    }

    /// Shows an imported sticker pack, or says why it was not added.
    pub(super) fn sticker_pack_imported(&mut self, result: Result<String, String>) {
        match result {
            Ok(name) => {
                self.emit_stickers();
                self.emit(Event::Info(
                    crate::i18n::gettext(self.locale, "Added sticker pack \"{name}\"")
                        .replace("{name}", &name.to_string()),
                ));
            }
            Err(error) if error.is_empty() => self.emit_stickers(),
            Err(error) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not add sticker pack: {error}")
                    .replace("{error}", &sticker_failure(self.locale, &error)),
            )),
        }
    }
}

impl Worker {
    /// Sends the picker its shelves after a picker download settles: once
    /// every [`SHELF_REFRESH_EVERY`] arrivals, and when none is left in
    /// flight. Listing the shelves scans the archive, and Recent is sorted
    /// by use, so each arrival lands mid-grid and shifts the tiles after it:
    /// a refresh per arrival would keep a send queued behind the scans and
    /// reshuffle the open picker under the reader (#165).
    pub(super) fn picker_sticker_settled(&mut self, arrived: bool) {
        if arrived {
            self.picker.arrivals += 1;
        }
        if self.picker_downloads() == 0 || self.picker.arrivals >= SHELF_REFRESH_EVERY {
            self.picker.arrivals = 0;
            self.emit_stickers();
        }
    }

    /// Picker downloads in flight, recent and chat stickers together, which
    /// share one limit.
    pub(super) fn picker_downloads(&self) -> usize {
        self.picker.fetches.len() + self.picker.downloads.len()
    }

    /// Fetches the stickers a rate limit left behind, once its pause is over.
    pub(super) fn resume_sticker_fetches(&mut self) {
        if self.picker.resume && self.picker.pace.open(Instant::now()) {
            self.picker.resume = false;
            self.fetch_missing_stickers();
        }
    }

    /// Downloads missing recent and archived stickers for the picker.
    pub(super) fn fetch_missing_stickers(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        // A few at a time, and none while the server asked to wait: each
        // arrival starts the next (#298).
        if !self.picker.pace.open(Instant::now()) {
            return;
        }
        let phone = match self.archive.phone_stickers() {
            Ok(list) => list,
            Err(error) => {
                log::warn!("could not list the phone's stickers: {error}");
                Vec::new()
            }
        };
        let dir = self.dirs.sticker_cache_dir();
        for sticker in phone.into_iter().filter(|sticker| sticker.path.is_none()) {
            if self.picker_downloads() >= sticker_pace::IN_FLIGHT {
                break;
            }
            if self.picker.failed.contains(&sticker.hash)
                || !self.picker.fetches.insert(sticker.hash.clone())
            {
                continue;
            }
            let Ok(meta) = wa::StickerMetadata::decode_from_slice(&sticker.raw) else {
                self.picker.fetches.remove(&sticker.hash);
                continue;
            };
            if attachment_is_too_large(meta.file_length) {
                self.picker.fetches.remove(&sticker.hash);
                log::info!("recent sticker exceeds the attachment download limit");
                continue;
            }
            let client = client.clone();
            let commands = self.commands.clone();
            let dir = dir.clone();
            let hash = sticker.hash;
            tokio::spawn(async move {
                // The shelf waits for the whole batch, so none may hang.
                let deadline = attachment_deadline(meta.file_length);
                let result = with_attachment_deadline(deadline, async {
                    let path = dir.join(format!("{hash}.webp"));
                    let sticker = PhoneSticker(meta);
                    download_attachment(&client, &sticker, &dir, &path, ATTACHMENT_DOWNLOAD_LIMIT)
                        .await
                })
                .await;
                let _ = commands.send(Command::StickerFetched { hash, result });
            });
        }
        // Rows that failed this session are skipped below; asking for that
        // many more keeps them from filling the window and hiding the rest.
        let limit = STICKER_FETCH_LIMIT + self.picker.downloads_failed.len();
        match self.archive.stickers_without_file(limit) {
            Ok(list) => {
                for key in list {
                    if self.picker_downloads() >= sticker_pace::IN_FLIGHT {
                        break;
                    }
                    // One already downloading for its chat is not the picker's.
                    let downloading =
                        self.downloads
                            .contains(&(key.0.clone(), key.1.clone(), None));
                    if downloading
                        || self.picker.downloads_failed.contains(&key)
                        || !self.picker.downloads.insert(key.clone())
                    {
                        continue;
                    }
                    let (chat, id) = key;
                    self.download(chat, id);
                }
            }
            Err(error) => log::warn!("could not list unfetched stickers: {error}"),
        }
    }

    /// Root directory for sticker packs.
    pub(super) fn packs_dir(&self) -> PathBuf {
        self.dirs.saved_sticker_dir().join("packs")
    }

    /// Returns sticker packs, newest first.
    pub(super) fn sticker_packs(&self) -> Vec<crate::model::StickerPack> {
        super::super::sticker_store::packs(&self.packs_dir())
    }

    /// Returns saved sticker files, newest first.
    pub(super) fn saved_stickers(&self) -> Vec<PathBuf> {
        super::super::sticker_store::saved(&self.dirs.saved_sticker_dir())
    }
}

impl Worker {
    /// Files a downloaded picker sticker and starts the next missing ones.
    pub(super) fn sticker_fetched(&mut self, hash: String, result: Result<PathBuf, String>) {
        self.picker.fetches.remove(&hash);
        match &result {
            Ok(path) => {
                if self.archive.set_sticker_path(&hash, path).is_err() {
                    log::warn!("could not file a sticker");
                }
            }
            Err(error) if sticker_pace::rate_limited(error) => {
                log::warn!("sticker downloads paused: the server asked to slow down");
                self.picker.pace.limited(Instant::now());
                self.picker.resume = true;
            }
            Err(_error) => {
                log::warn!("could not fetch a sticker");
                self.picker.failed.insert(hash);
            }
        }
        let arrived = result.is_ok();
        // The next missing ones take the freed places.
        self.fetch_missing_stickers();
        self.picker_sticker_settled(arrived);
    }
}
