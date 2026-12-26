//! File dialogs, and showing or copying files outside the app.

use super::*;

impl Worker {
    /// Asks for the files to send to a chat.
    pub(super) fn pick_files(&mut self, chat: ChatId, documents: bool) {
        let commands = self.commands.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            let paths = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Send to WhatsApp"))
                .pick_files()
                .unwrap_or_default();
            let _ = commands.send(Command::Picked {
                chat,
                paths,
                documents,
            });
        });
    }

    /// Asks for the folder downloads are saved in.
    pub(super) fn pick_download_folder(&mut self) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(
                    locale,
                    "Choose a folder for downloads",
                ))
                .pick_folder()
            {
                let _ = events.send(Event::DownloadFolderPicked(path));
                waker.wake();
            }
        });
    }

    /// Asks for a wallpaper image and imports it.
    pub(super) fn pick_wallpaper_image(&mut self) {
        let dirs = self.dirs.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Choose a wallpaper image"))
                .add_filter(
                    crate::i18n::gettext(locale, "Images"),
                    &["jpg", "jpeg", "png", "webp", "gif"],
                )
                .pick_file()
            else {
                return;
            };
            let result = crate::wallpaper::import(&path, &dirs.state);
            let _ = events.send(Event::WallpaperImagePicked(result));
            waker.wake();
        });
    }

    /// Asks where to save an attachment and copies it there.
    pub(super) fn save_attachment_as(&mut self, source: PathBuf, name: String) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;
        let save_dir = shared_save_dir();

        tokio::task::spawn_blocking(move || {
            let mut dialog = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Save attachment"))
                .set_file_name(&name);
            if let Some(start) = save_dialog_dir(remembered_save_dir(&save_dir)) {
                dialog = dialog.set_directory(start);
            }
            // Cancelling the dialog saves nothing and says nothing.
            let Some(target) = dialog.save_file() else {
                return;
            };
            if let Some(parent) = target.parent() {
                note_save_dir(&save_dir, parent);
            }
            let event = match copy_unless_same_file(&source, &target) {
                Ok(()) => Event::Info(
                    crate::i18n::gettext(locale, "Saved {}").replacen(
                        "{}",
                        &target
                            .file_name()
                            .map_or_else(
                                || name.clone(),
                                |name| name.to_string_lossy().into_owned(),
                            )
                            .to_string(),
                        1,
                    ),
                ),
                Err(error) => Event::Error(
                    crate::i18n::gettext(locale, "Could not save the attachment: {error}")
                        .replace("{error}", &error.to_string()),
                ),
            };
            let _ = events.send(event);
            waker.wake();
        });
    }

    /// Shows a message's file in the file manager.
    pub(super) fn show_file_in_folder(&mut self, chat: ChatId, message: String, path: PathBuf) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let commands = self.commands.clone();
        let locale = self.locale;
        tokio::task::spawn_blocking(move || match crate::opener::show_in_folder(&path) {
            Ok(()) => {}
            Err(crate::opener::RevealError::Missing) => {
                let _ = commands.send(Command::AttachmentMissing {
                    chat,
                    message,
                    card: None,
                    path,
                });
                let _ = events.send(Event::Error(
                    crate::i18n::gettext(
                        locale,
                        "This file is no longer on this computer. Download it again.",
                    )
                    .into_owned(),
                ));
                waker.wake();
            }
            Err(crate::opener::RevealError::Other(error)) => {
                let _ = events.send(Event::Error(error));
                waker.wake();
            }
        });
    }

    /// Opens the log file, or shows it in its folder.
    pub(super) fn open_log(&mut self, path: PathBuf) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;
        tokio::task::spawn_blocking(move || {
            if let Err(error) = crate::opener::open_or_reveal(locale, &path) {
                let _ = events.send(Event::Error(error));
                waker.wake();
            }
        });
    }

    /// Asks for a folder and copies an album into it.
    pub(super) fn save_attachments(&mut self, files: Vec<(PathBuf, String)>) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;
        let save_dir = shared_save_dir();

        tokio::task::spawn_blocking(move || {
            let mut dialog =
                rfd::FileDialog::new().set_title(crate::i18n::gettext(locale, "Save album"));
            if let Some(start) = save_dialog_dir(remembered_save_dir(&save_dir)) {
                dialog = dialog.set_directory(start);
            }
            let Some(folder) = dialog.pick_folder() else {
                return;
            };
            note_save_dir(&save_dir, &folder);
            let mut saved = 0usize;
            let mut failed = Vec::new();
            for (source, name) in files {
                match save_album_copy(&source, &folder, &name) {
                    Ok(_) => saved += 1,
                    Err(error) => failed.push(format!("{name}: {error}")),
                }
            }
            let saved_words = crate::i18n::gettext(locale, "Saved {saved} album attachments")
                .replace("{saved}", &saved.to_string());
            let event = if failed.is_empty() {
                Event::Info(saved_words)
            } else {
                Event::Error(crate::i18n::fill(
                    &crate::i18n::gettext(
                        locale,
                        "{saved} saved; {failed} could not be saved: {names}",
                    ),
                    &[
                        ("saved", &saved.to_string()),
                        ("failed", &failed.len().to_string()),
                        ("names", &failed.join("; ")),
                    ],
                ))
            };
            let _ = events.send(event);
            waker.wake();
        });
    }

    /// Decodes a picture for the clipboard.
    pub(super) fn prepare_clipboard_image(&mut self, path: PathBuf) {
        let events = self.events.clone();
        let waker = self.waker.clone();
        tokio::task::spawn_blocking(move || {
            let result = image::open(&path)
                .map_err(|error| error.to_string())
                .map(|img| {
                    let rgba = img.to_rgba8();
                    let (width, height) = rgba.dimensions();
                    crate::model::DecodedImage {
                        width: width as usize,
                        height: height as usize,
                        bytes: rgba.into_raw(),
                    }
                });
            let _ = events.send(Event::ClipboardImage(result));
            waker.wake();
        });
    }
}
