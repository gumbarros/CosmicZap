//! The sticker picker's shelves and their downloads.

use super::*;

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
            self.sticker_arrivals += 1;
        }
        if self.picker_downloads() == 0 || self.sticker_arrivals >= SHELF_REFRESH_EVERY {
            self.sticker_arrivals = 0;
            self.emit_stickers();
        }
    }

    /// Picker downloads in flight, recent and chat stickers together, which
    /// share one limit.
    pub(super) fn picker_downloads(&self) -> usize {
        self.sticker_fetches.len() + self.sticker_downloads.len()
    }

    /// Fetches the stickers a rate limit left behind, once its pause is over.
    pub(super) fn resume_sticker_fetches(&mut self) {
        if self.sticker_resume && self.sticker_pace.open(Instant::now()) {
            self.sticker_resume = false;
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
        if !self.sticker_pace.open(Instant::now()) {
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
            if self.sticker_failed.contains(&sticker.hash)
                || !self.sticker_fetches.insert(sticker.hash.clone())
            {
                continue;
            }
            let Ok(meta) = wa::StickerMetadata::decode_from_slice(&sticker.raw) else {
                self.sticker_fetches.remove(&sticker.hash);
                continue;
            };
            if attachment_is_too_large(meta.file_length) {
                self.sticker_fetches.remove(&sticker.hash);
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
        let limit = STICKER_FETCH_LIMIT + self.sticker_download_failed.len();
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
                        || self.sticker_download_failed.contains(&key)
                        || !self.sticker_downloads.insert(key.clone())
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
        self.sticker_fetches.remove(&hash);
        match &result {
            Ok(path) => {
                if self.archive.set_sticker_path(&hash, path).is_err() {
                    log::warn!("could not file a sticker");
                }
            }
            Err(error) if sticker_pace::rate_limited(error) => {
                log::warn!("sticker downloads paused: the server asked to slow down");
                self.sticker_pace.limited(Instant::now());
                self.sticker_resume = true;
            }
            Err(_error) => {
                log::warn!("could not fetch a sticker");
                self.sticker_failed.insert(hash);
            }
        }
        let arrived = result.is_ok();
        // The next missing ones take the freed places.
        self.fetch_missing_stickers();
        self.picker_sticker_settled(arrived);
    }
}
