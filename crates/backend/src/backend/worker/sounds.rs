//! Picks notification sounds and copies them into place.

use super::*;

impl Worker {
    /// Asks for a chat's own notification sound.
    pub(super) fn pick_chat_sound(&mut self, chat: ChatId) {
        let root = crate::sounds::chat_root(&self.dirs.state);
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Choose a notification sound"))
                .add_filter(
                    crate::i18n::gettext(locale, "Audio"),
                    &["wav", "mp3", "ogg", "oga"],
                )
                .pick_file()
            {
                let result = crate::sounds::import(&path, &root);
                let _ = events.send(Event::ChatSoundPicked { chat, result });
                waker.wake();
            }
        });
    }

    /// Asks for the sound of messages or of mentions.
    pub(super) fn pick_notification_sound(&mut self, mention: bool, root: PathBuf) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Choose a notification sound"))
                .add_filter(
                    crate::i18n::gettext(locale, "Audio"),
                    &["wav", "mp3", "ogg", "oga"],
                )
                .pick_file()
            {
                let result = crate::sounds::import(&path, &root);
                let _ = events.send(Event::NotificationSoundPicked { mention, result });
                waker.wake();
            }
        });
    }

    /// Copies a notification sound kept elsewhere into the app's folder.
    pub(super) fn adopt_sound(&mut self, mention: bool, from: PathBuf, root: PathBuf) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || match crate::sounds::import(&from, &root) {
            Ok(to) => {
                let _ = events.send(Event::SoundAdopted { mention, from, to });
                waker.wake();
            }
            Err(error) => log::warn!("could not copy a notification sound: {error}"),
        });
    }

    /// Copies the chats' sounds kept elsewhere into the app's folder.
    pub(super) fn adopt_chat_sounds(&mut self) {
        let sounds = crate::sounds::external_chat_sounds(&self.archive, &self.dirs.state);
        if !sounds.is_empty() {
            let root = crate::sounds::chat_root(&self.dirs.state);
            let commands = self.commands.clone();
            tokio::task::spawn_blocking(move || {
                let copied = sounds
                    .into_iter()
                    .filter_map(|(chat, from)| match crate::sounds::import(&from, &root) {
                        Ok(to) => Some((chat, from, to)),
                        Err(error) => {
                            log::warn!("could not copy a chat's notification sound: {error}");
                            None
                        }
                    })
                    .collect();
                let _ = commands.send(Command::ChatSoundsAdopted(copied));
            });
        }
    }

    /// Points the chats at the copies of their sounds.
    pub(super) fn chat_sounds_adopted(&mut self, copied: Vec<(ChatId, PathBuf, PathBuf)>) {
        // A chat merged under its phone number while its sound was
        // copied takes the copy there, if it still names the file.
        let copied = copied
            .into_iter()
            .map(|(chat, from, to)| (self.canonical_str(&chat), from, to))
            .collect();
        for chat in crate::sounds::apply_adopted(&self.archive, copied) {
            self.emit_chat(&chat);
        }
    }
}
