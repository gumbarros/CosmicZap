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

/// The folder save dialogs last settled on, for the whole run and every
/// account: a field per worker would forget it on an account switch, and
/// the folder is the operating system's, not an account's (#1435).
pub(super) fn shared_save_dir() -> Arc<std::sync::Mutex<Option<PathBuf>>> {
    static SAVE_DIR: std::sync::OnceLock<Arc<std::sync::Mutex<Option<PathBuf>>>> =
        std::sync::OnceLock::new();
    SAVE_DIR
        .get_or_init(|| Arc::new(std::sync::Mutex::new(None)))
        .clone()
}

/// Where a save dialog opens: the folder the last one settled on while it is
/// still there, else the user's Downloads (#1435).
pub(super) fn save_dialog_dir(remembered: Option<PathBuf>) -> Option<PathBuf> {
    remembered.filter(|dir| dir.is_dir()).or_else(|| {
        directories::UserDirs::new().and_then(|dirs| dirs.download_dir().map(Path::to_path_buf))
    })
}

/// Whether `dir` belongs to the document portal, which stands in for the
/// folder the person chose when the Flatpak cannot see it. It holds that one
/// file, so a dialog opened there would show nothing else.
pub(super) fn in_document_portal(dir: &Path) -> bool {
    dir.starts_with("/run/flatpak/doc")
        || dir
            .strip_prefix("/run/user")
            .is_ok_and(|rest| rest.iter().nth(1).is_some_and(|name| name == "doc"))
}

/// Note where a save dialog settled, for the next one (#1435).
pub(super) fn note_save_dir(save_dir: &Arc<std::sync::Mutex<Option<PathBuf>>>, dir: &Path) {
    if in_document_portal(dir) {
        return;
    }
    if let Ok(mut remembered) = save_dir.lock() {
        *remembered = Some(dir.to_path_buf());
    }
}

/// The folder the last save dialog settled on, if any (#1435).
pub(super) fn remembered_save_dir(
    save_dir: &Arc<std::sync::Mutex<Option<PathBuf>>>,
) -> Option<PathBuf> {
    save_dir
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Copy `source` to `target`, skipping a target that is the source itself:
/// `fs::copy` truncates the destination first, which would empty the file.
pub(super) fn copy_unless_same_file(source: &Path, target: &Path) -> std::io::Result<()> {
    if is_same_file(source, target) {
        return Ok(());
    }
    std::fs::copy(source, target)?;
    Ok(())
}

/// Whether both paths already name one existing file, through links or case.
pub(super) fn is_same_file(source: &Path, target: &Path) -> bool {
    let (Ok(source_path), Ok(target_path)) = (source.canonicalize(), target.canonicalize()) else {
        return false;
    };
    if source_path == target_path {
        return true;
    }
    use std::os::unix::fs::MetadataExt;
    if let (Ok(a), Ok(b)) = (std::fs::metadata(source), std::fs::metadata(target)) {
        return a.dev() == b.dev() && a.ino() == b.ino();
    }
    false
}

/// Reserve each destination atomically, including when another save is racing
/// us. Checking existence before fs::copy could still overwrite a user's file.
pub(super) fn save_album_copy(
    source: &Path,
    folder: &Path,
    name: &str,
) -> std::io::Result<PathBuf> {
    use std::io::ErrorKind;
    let name = Path::new(name)
        .file_name()
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidInput, "Invalid attachment name"))?;
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or(name).to_string_lossy();
    let extension = path
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    let mut input = std::fs::File::open(source)?;
    let mut number = 1usize;
    loop {
        let target = if number == 1 {
            folder.join(name)
        } else {
            folder.join(format!("{stem} ({number}){extension}"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut output) => {
                if let Err(error) = std::io::copy(&mut input, &mut output) {
                    drop(output);
                    let _ = std::fs::remove_file(&target);
                    return Err(error);
                }
                drop(output);
                return Ok(target);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}
