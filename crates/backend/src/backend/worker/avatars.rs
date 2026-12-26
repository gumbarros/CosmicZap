//! Profile pictures: lookups, downloads, retries, and the local cache.

use super::*;

impl Worker {
    /// Asks for a new profile picture.
    pub(super) fn pick_profile_picture(&mut self) {
        let commands = self.commands.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title(crate::i18n::gettext(locale, "Choose a profile picture"))
                .add_filter(
                    crate::i18n::gettext(locale, "Images"),
                    &["jpg", "jpeg", "png", "webp", "gif"],
                )
                .pick_file()
            else {
                return;
            };
            match profile_picture_jpeg(&path) {
                Ok(bytes) => {
                    let _ = commands.send(Command::SetProfilePicture(bytes));
                }
                Err(error) => {
                    let _ = events.send(Event::Error(
                        crate::i18n::gettext(locale, "Could not use this picture: {error}")
                            .replace("{error}", &sticker_failure(locale, &error)),
                    ));
                }
            }
            waker.wake();
        });
    }

    /// Changes our profile picture on WhatsApp.
    pub(super) fn set_profile_picture(&mut self, bytes: Vec<u8>) {
        let Some(client) = self.client.clone() else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Connect to WhatsApp to change your profile picture.",
                )
                .into_owned(),
            ));
            return;
        };
        let session = self.account_session;
        let commands = self.commands.clone();
        let events = self.events.clone();
        let waker = self.waker.clone();
        let locale = self.locale;
        tokio::spawn(async move {
            match client.profile().set_profile_picture(bytes).await {
                Ok(_) => {
                    let _ = commands.send(Command::ProfileSaved {
                        session,
                        name: None,
                        about: None,
                        picture: true,
                    });
                }
                Err(error) => {
                    let _ = events.send(Event::Error(
                        crate::i18n::gettext(
                            locale,
                            "Could not change your profile picture: {error}",
                        )
                        .replace("{error}", &error.to_string()),
                    ));
                }
            }
            waker.wake();
        });
    }
}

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

impl Worker {
    pub(super) fn avatar_file(&self, id: &str, full: bool) -> PathBuf {
        self.dirs.avatar_file(id, full)
    }

    /// Drops the cached pictures of a chat whose picture changed, and fetches
    /// the new one unless it was removed.
    pub(super) fn refresh_avatar(&mut self, id: String, removed: bool) {
        let _ = std::fs::remove_file(self.avatar_file(&id, false));
        let _ = std::fs::remove_file(self.avatar_file(&id, true));
        if removed {
            self.emit(Event::Avatar {
                id: id.clone(),
                full: false,
                path: None,
                changed: false,
            });
            self.emit(Event::Avatar {
                id,
                full: true,
                path: None,
                changed: false,
            });
        } else {
            self.fetch_avatar(id.clone(), false, false);
            self.fetch_avatar(id, true, false);
        }
    }

    /// Shows a picture WhatsApp just accepted from us as the chat's own, in
    /// both sizes, without asking the server for it back: a lookup right after
    /// the change can still answer with the old one. The cached copies stay
    /// fresh for [`AVATAR_FRESH`] like any fetched picture.
    pub(super) fn show_sent_picture(&mut self, id: String, jpeg: Vec<u8>) {
        for full in [false, true] {
            let path = self.avatar_file(&id, full);
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, &jpeg));
            if written.is_err() {
                // The server has it either way.
                let _ = std::fs::remove_file(&path);
                self.fetch_avatar(id.clone(), full, false);
                continue;
            }
            self.emit(Event::Avatar {
                id: id.clone(),
                full,
                path: Some(path),
                changed: true,
            });
        }
    }

    pub(super) fn fetch_avatar(&mut self, id: String, full: bool, force: bool) {
        self.fetch_avatar_try(id, full, force, 0);
    }

    /// Fetches a picture as attempt number `attempt`, so a failure carries
    /// the count that the retry's fallback needs.
    pub(super) fn fetch_avatar_try(&mut self, id: String, full: bool, force: bool, attempt: u32) {
        let path = self.avatar_file(&id, full);
        let metadata = std::fs::metadata(&path).ok();
        let age = metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.elapsed().ok());
        if !avatar_lookup_due(age, force) {
            let path = metadata
                .is_some_and(|metadata| metadata.len() > 0)
                .then_some(path);
            self.emit(Event::Avatar {
                id,
                full,
                path,
                changed: false,
            });
            return;
        }
        // An older picture shows at once, and through a lookup that fails:
        // the initials are for people without one (#661).
        if let Some(path) = last_avatar(&path) {
            self.emit(Event::Avatar {
                id: id.clone(),
                full,
                path: Some(path),
                changed: false,
            });
        }
        if id.ends_with("@newsletter") {
            self.fetch_channel_avatar(id, full, force, attempt);
            return;
        }
        // Try both of our ids for our profile picture.
        let candidates: Vec<Jid> = if self.is_me(&id) || id == self.me() {
            [self.own.pn.clone(), self.own.lid.clone()]
                .into_iter()
                .flatten()
                .filter_map(|id| Self::jid_of(&id))
                .collect()
        } else {
            Self::jid_of(&id).into_iter().collect()
        };
        if candidates.is_empty() {
            let path = last_avatar(&path);
            self.emit(Event::Avatar {
                id,
                full,
                path,
                changed: false,
            });
            return;
        }
        let connected = self
            .client
            .as_ref()
            .is_some_and(|client| client.is_socket_connected());
        let Some(client) = self.client.clone().filter(|_| connected) else {
            // Defer profile-picture lookup until connected, keeping a forced
            // lookup forced and its failure count across the wait.
            let pending = self.pending_avatars.entry((id, full)).or_default();
            pending.attempts = pending.attempts.max(attempt);
            pending.force |= force;
            return;
        };
        let commands = self.commands.clone();
        let community = self.archive.is_community(&id);
        tokio::spawn(async move {
            let fetched = async {
                let mut picture = None;
                let mut failed = false;
                'lookup: for jid in &candidates {
                    for preview in [!full, false] {
                        let target = if community {
                            whatsapp_rust::ProfilePictureTarget::Community(jid)
                        } else if jid.is_group() {
                            whatsapp_rust::ProfilePictureTarget::Group(jid)
                        } else {
                            whatsapp_rust::ProfilePictureTarget::Contact(jid)
                        };
                        let size = if preview {
                            whatsapp_rust::ProfilePictureType::Preview
                        } else {
                            whatsapp_rust::ProfilePictureType::Full
                        };
                        let request = whatsapp_rust::ProfilePictureRequest::new(target, size);
                        match client
                            .pictures()
                            .lookup(request)
                            .await
                            .map(|lookup| lookup.into_found())
                        {
                            Ok(Some(found)) => {
                                picture = Some(found);
                                break 'lookup;
                            }
                            Ok(None) => {}
                            Err(error) => {
                                log::debug!("picture lookup failed: {error}");
                                failed = true;
                            }
                        }
                    }
                }
                let Some(picture) = picture else {
                    return if failed {
                        Err("lookup failed".to_owned())
                    } else {
                        Ok(None)
                    };
                };
                download_avatar(picture.url, path)
                    .await
                    .map(|(path, changed)| Some((path, changed)))
            }
            .await;
            match fetched {
                Ok(found) => {
                    let (path, changed) = match found {
                        Some((path, changed)) => (Some(path), changed),
                        None => (None, false),
                    };
                    let _ = commands.send(Command::AvatarFetched {
                        id,
                        full,
                        path,
                        changed,
                    });
                }
                Err(error) => {
                    log::debug!("no picture for {id} yet: {error}");
                    let _ = commands.send(Command::AvatarFailed {
                        id,
                        full,
                        force,
                        attempt,
                    });
                }
            }
        });
    }

    /// Records a failed lookup. The count is kept across retries, so the
    /// fallback in [`Self::retry_pending_avatars`] is reached and the asking
    /// stops.
    pub(super) fn avatar_failed(&mut self, id: String, full: bool, force: bool, attempt: u32) {
        let pending = self.pending_avatars.entry((id, full)).or_default();
        pending.attempts = pending.attempts.max(attempt + 1);
        pending.force |= force;
    }

    /// Retries deferred or failed profile-picture requests.
    pub(super) fn retry_avatars(&mut self) {
        if !self
            .client
            .as_ref()
            .is_some_and(|client| client.is_socket_connected())
        {
            return;
        }
        self.retry_pending_avatars();
    }

    /// Asks again for every picture held for the connection, once the link
    /// is up.
    pub(super) fn retry_pending_avatars(&mut self) {
        let due: Vec<(String, bool)> = self.pending_avatars.keys().cloned().collect();
        for (id, full) in due {
            let pending = self
                .pending_avatars
                .remove(&(id.clone(), full))
                .unwrap_or_default();
            if pending.attempts >= 3 {
                let path = last_avatar(&self.avatar_file(&id, full));
                self.emit(Event::Avatar {
                    id,
                    full,
                    path,
                    changed: false,
                });
                continue;
            }
            self.fetch_avatar_try(id, full, pending.force, pending.attempts);
        }
    }
}
