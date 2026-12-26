//! Makes stickers from pictures.

use super::*;

impl Worker {
    /// Asks for the picture to make a sticker from.
    pub(super) fn pick_sticker_picture(&mut self) {
        let commands = self.commands.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            let result = match rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Make a sticker"))
                .add_filter(
                    crate::i18n::gettext(locale, "Pictures"),
                    &["png", "jpg", "jpeg", "webp", "gif"],
                )
                .pick_file()
            {
                Some(path) => std::fs::read(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| super::super::sticker_maker::inspect(&bytes))
                    .map(|(width, height, transparent)| (path, width, height, transparent)),
                // Ignore file-picker cancellation.
                None => Err(String::new()),
            };
            let _ = commands.send(Command::StickerPicturePicked { result });
        });
    }

    /// Hands the picked picture to the sticker maker.
    pub(super) fn sticker_picture_picked(
        &mut self,
        result: Result<(PathBuf, u32, u32, bool), String>,
    ) {
        match result {
            Ok((path, width, height, transparent)) => self.emit(Event::StickerPicture {
                path,
                width,
                height,
                transparent,
            }),
            Err(error) if error.is_empty() => {}
            Err(error) => self.emit(Event::Error(sticker_failure(self.locale, &error))),
        }
    }

    /// Makes a sticker from a picture.
    pub(super) fn make_sticker(
        &mut self,
        source: PathBuf,
        crop: crate::model::StickerCrop,
        transparent: bool,
        emojis: Vec<String>,
        chat: Option<ChatId>,
        quoting: Option<crate::model::ReplyTarget>,
    ) {
        let commands = self.commands.clone();
        let dir = self.dirs.sticker_cache_dir().join("made");
        tokio::task::spawn_blocking(move || {
            let result = std::fs::read(&source)
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    super::super::sticker_maker::make(&bytes, crop, transparent, &emojis)
                })
                .and_then(|sticker| {
                    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
                    let hash = super::super::sticker_store::content_hash(&sticker);
                    let path = dir.join(format!("{hash}.webp"));
                    std::fs::write(&path, sticker).map_err(|error| error.to_string())?;
                    Ok(path)
                });
            let _ = commands.send(Command::StickerMade {
                result,
                chat,
                quoting,
            });
        });
    }

    /// Sends the new sticker to its chat, or adds it to the favorites.
    pub(super) fn sticker_made(
        &mut self,
        result: Result<PathBuf, String>,
        chat: Option<ChatId>,
        quoting: Option<crate::model::ReplyTarget>,
    ) {
        match (result, chat) {
            (Ok(path), Some(chat)) => self.send_sticker(chat, path, quoting),
            (Ok(path), None) => {
                self.favorite_sticker(&path);
                self.emit(Event::Info(
                    crate::i18n::gettext(self.locale, "Added to favorites").into_owned(),
                ));
            }
            (Err(error), _) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not make the sticker: {error}")
                    .replace("{error}", &sticker_failure(self.locale, &error)),
            )),
        }
    }
}
