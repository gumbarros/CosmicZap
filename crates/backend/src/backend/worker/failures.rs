//! Failure texts, said in the interface's language.

pub(super) const ATTACHMENT_LIMIT_ERROR: &str =
    "This attachment is larger than the 64 MiB automatic download limit";

/// [`ATTACHMENT_LIMIT_ERROR`], said in the interface's language.
pub(super) fn attachment_limit_text(locale: crate::i18n::Locale) -> String {
    crate::i18n::gettext(
        locale,
        "This attachment is larger than the 64 MiB automatic download limit",
    )
    .into_owned()
}

/// Why a sticker or a picture could not be made, imported or kept, said in
/// the interface's language. The maker, the editor and the importer name
/// their reasons in English, since they have no language; a reason that
/// carries the system's words is recognised by its start. Anything else is
/// passed on as it came.
pub(super) fn sticker_failure(locale: crate::i18n::Locale, failure: &str) -> String {
    match failure {
        "Could not encode the sticker" => {
            crate::i18n::gettext(locale, "Could not encode the sticker")
        }
        "This picture could not be read" => {
            crate::i18n::gettext(locale, "This picture could not be read")
        }
        "This picture is too large to draw on" => {
            crate::i18n::gettext(locale, "This picture is too large to draw on")
        }
        "A pack needs a name" => crate::i18n::gettext(locale, "A pack needs a name"),
        "Missing pack_id. Copy the full signal.art link" => {
            crate::i18n::gettext(locale, "Missing pack_id. Copy the full signal.art link")
        }
        "Missing or invalid pack_key. Copy the full signal.art link" => crate::i18n::gettext(
            locale,
            "Missing or invalid pack_key. Copy the full signal.art link",
        ),
        "The sticker data is incomplete" => {
            crate::i18n::gettext(locale, "The sticker data is incomplete")
        }
        "Could not derive the sticker key" => {
            crate::i18n::gettext(locale, "Could not derive the sticker key")
        }
        "The key does not match this pack" => {
            crate::i18n::gettext(locale, "The key does not match this pack")
        }
        "Could not decrypt the sticker pack" => {
            crate::i18n::gettext(locale, "Could not decrypt the sticker pack")
        }
        "The sticker manifest is incomplete" => {
            crate::i18n::gettext(locale, "The sticker manifest is incomplete")
        }
        "The sticker manifest contains an invalid number" => {
            crate::i18n::gettext(locale, "The sticker manifest contains an invalid number")
        }
        "The sticker manifest contains an unknown field" => {
            crate::i18n::gettext(locale, "The sticker manifest contains an unknown field")
        }
        "This pack contains no stickers" => {
            crate::i18n::gettext(locale, "This pack contains no stickers")
        }
        "No stickers could be read from this pack" => {
            crate::i18n::gettext(locale, "No stickers could be read from this pack")
        }
        "Too many sticker packs have this name" => {
            crate::i18n::gettext(locale, "Too many sticker packs have this name")
        }
        // Around the system's or WhatsApp's own words.
        written => {
            if let Some(rest) = written.strip_prefix("This picture could not be read: ") {
                return crate::i18n::gettext(locale, "This picture could not be read: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("Could not write the picture: ") {
                return crate::i18n::gettext(locale, "Could not write the picture: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("Could not open the file: ") {
                return crate::i18n::gettext(locale, "Could not open the file: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("This file is not a sticker archive: ") {
                return crate::i18n::gettext(locale, "This file is not a sticker archive: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("This is not a sticker pack: ") {
                return crate::i18n::gettext(locale, "This is not a sticker pack: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("Could not write the sticker pack: ") {
                return crate::i18n::gettext(locale, "Could not write the sticker pack: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("Could not create the pack folder: ") {
                return crate::i18n::gettext(locale, "Could not create the pack folder: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("Could not read the Signal certificate: ") {
                return crate::i18n::gettext(
                    locale,
                    "Could not read the Signal certificate: {error}",
                )
                .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("signal.art request failed: ") {
                return crate::i18n::gettext(locale, "signal.art request failed: {error}")
                    .replace("{error}", rest);
            }
            if let Some(rest) = written.strip_prefix("Could not read the signal.art response: ") {
                return crate::i18n::gettext(
                    locale,
                    "Could not read the signal.art response: {error}",
                )
                .replace("{error}", rest);
            }
            std::borrow::Cow::Borrowed(written)
        }
    }
    .into_owned()
}

/// Why the archive could not be opened, said in the interface's language.
/// The archive and the keyring name their reasons in English, since they
/// have no language, each link of the failure's chain on its own as the chain
/// is shown. What the system wrote stays as it came.
pub(super) fn archive_failure(locale: crate::i18n::Locale, error: &anyhow::Error) -> String {
    error
        .chain()
        .map(|cause| {
            match cause.to_string().as_str() {
                "Archive has no parent directory" => crate::i18n::gettext(
                    locale,
                    "Archive has no parent directory",
                ),
                "The OS keyring could not open CosmicZap's archive key" => crate::i18n::gettext(
                    locale,
                    "The OS keyring could not open CosmicZap's archive key",
                ),
                "Unlock your OS keyring and restart CosmicZap" => crate::i18n::gettext(
                    locale,
                    "Unlock your OS keyring and restart CosmicZap",
                ),
                "The archive key in the OS keyring is invalid" => crate::i18n::gettext(
                    locale,
                    "The archive key in the OS keyring is invalid",
                ),
                "The archive is encrypted but its OS keyring key is missing. Restore the original keyring; the archive has not been changed" => {
                    crate::i18n::gettext(
                        locale,
                        "The archive is encrypted but its OS keyring key is missing. Restore the original keyring; the archive has not been changed",
                    )
                }
                "Could not generate an archive key" => crate::i18n::gettext(
                    locale,
                    "Could not generate an archive key",
                ),
                "Could not save the archive key in the OS keyring" => crate::i18n::gettext(
                    locale,
                    "Could not save the archive key in the OS keyring",
                ),
                "Could not verify the saved archive key" => crate::i18n::gettext(
                    locale,
                    "Could not verify the saved archive key",
                ),
                "The OS keyring did not retain the archive key" => crate::i18n::gettext(
                    locale,
                    "The OS keyring did not retain the archive key",
                ),
                "This build does not support encrypted archives" => crate::i18n::gettext(
                    locale,
                    "This build does not support encrypted archives",
                ),
                "The archive could not be unlocked with its OS keyring key" => crate::i18n::gettext(
                    locale,
                    "The archive could not be unlocked with its OS keyring key",
                ),
                "Close other programs using the archive before migrating it" => crate::i18n::gettext(
                    locale,
                    "Close other programs using the archive before migrating it",
                ),
                "Archive path is not UTF-8" => {
                    crate::i18n::gettext(locale, "Archive path is not UTF-8")
                }
                "The encrypted archive failed its integrity check" => crate::i18n::gettext(
                    locale,
                    "The encrypted archive failed its integrity check",
                ),
                "Could not replace the archive with its encrypted copy" => crate::i18n::gettext(
                    locale,
                    "Could not replace the archive with its encrypted copy",
                ),
                "Could not verify the copied archive key" => crate::i18n::gettext(
                    locale,
                    "Could not verify the copied archive key",
                ),
                "The OS keyring did not retain the copied archive key" => crate::i18n::gettext(
                    locale,
                    "The OS keyring did not retain the copied archive key",
                ),
                written => std::borrow::Cow::Borrowed(written),
            }
            .into_owned()
        })
        .collect::<Vec<_>>()
        .join(": ")
}

/// One of the worker's own failures, said in the interface's language. A
/// download or a send names why it failed deep inside, where the same words
/// may be read as a sign (a pause, a re-upload), so they are translated only
/// on their way to the window: by the worker for a failure it files itself,
/// and by a send's task before it wraps the reason in its own sentence. What
/// WhatsApp or the system wrote stays as it came.
pub(super) fn failure_text(locale: crate::i18n::Locale, failure: &str) -> String {
    match failure {
        "Download timed out" => crate::i18n::gettext(locale, "Download timed out"),
        "This attachment is no longer in the archive" => {
            crate::i18n::gettext(locale, "This attachment is no longer in the archive")
        }
        "Could not record the downloaded file in the archive. The file has been kept" => {
            crate::i18n::gettext(
                locale,
                "Could not record the downloaded file in the archive. The file has been kept",
            )
        }
        "Could not create a unique attachment staging file" => {
            crate::i18n::gettext(locale, "Could not create a unique attachment staging file")
        }
        "No longer available on WhatsApp's servers" => {
            crate::i18n::gettext(locale, "No longer available on WhatsApp's servers")
        }
        "Still fetching from your phone. Try again in a moment" => crate::i18n::gettext(
            locale,
            "Still fetching from your phone. Try again in a moment",
        ),
        "Upload cancelled" => crate::i18n::gettext(locale, "Upload cancelled"),
        "The application is shutting down" => {
            crate::i18n::gettext(locale, "The application is shutting down")
        }
        "Could not save the group message recipients" => {
            crate::i18n::gettext(locale, "Could not save the group message recipients")
        }
        "Clipboard image data is invalid" => {
            crate::i18n::gettext(locale, "Clipboard image data is invalid")
        }
        "View once is only available for photos" => {
            crate::i18n::gettext(locale, "View once is only available for photos")
        }
        "Could not attach the reply context" => {
            crate::i18n::gettext(locale, "Could not attach the reply context")
        }
        ATTACHMENT_LIMIT_ERROR => std::borrow::Cow::Owned(attachment_limit_text(locale)),
        written => std::borrow::Cow::Borrowed(written),
    }
    .into_owned()
}

/// A short explanation for a failed invite lookup or join, said in the
/// interface's language. Protocol errors can carry identifiers, so only the
/// kind of failure is shown.
pub(super) fn invite_error(locale: crate::i18n::Locale, error: &str) -> String {
    let error = error.to_ascii_lowercase();
    if error.contains("401") || error.contains("not-authorized") {
        crate::i18n::gettext(
            locale,
            "This link was reset or you are not allowed to join.",
        )
        .into_owned()
    } else if error.contains("404") || error.contains("item-not-found") || error.contains("invalid")
    {
        crate::i18n::gettext(locale, "This invite link is invalid or has been reset.").into_owned()
    } else if error.contains("410") || error.contains("gone") {
        crate::i18n::gettext(locale, "This invite link has expired.").into_owned()
    } else if error.contains("409") || error.contains("conflict") {
        crate::i18n::gettext(locale, "You are already in this group.").into_owned()
    } else if error.contains("406") || error.contains("full") {
        crate::i18n::gettext(locale, "This group is full.").into_owned()
    } else {
        crate::i18n::gettext(
            locale,
            "WhatsApp could not open this invite link. Try again later.",
        )
        .into_owned()
    }
}

/// What a refused change to a group's info says.
pub(super) fn group_edit_refusal_text(locale: crate::i18n::Locale) -> String {
    crate::i18n::gettext(
        locale,
        "Only admins can change this group's name and photo.",
    )
    .into_owned()
}

/// Whether WhatsApp refused a group change because we may not make it,
/// rather than failing to carry it out.
pub(super) fn group_edit_refused(error: &str) -> bool {
    ["forbidden", "not-authorized", "code=401", "code=403"]
        .iter()
        .any(|word| error.contains(word))
}
