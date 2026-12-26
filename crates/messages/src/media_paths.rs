//! Names and places of saved media files.

use super::*;

pub fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Reject the whole extension instead of repairing path syntax or truncating it.
/// This alphabet is safe on both Unix and Windows, regardless of the host OS.
pub fn safe_extension(extension: &str) -> String {
    if extension.is_empty()
        || extension.len() > 16
        || !extension
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return "bin".to_owned();
    }
    extension.to_ascii_lowercase()
}

pub(crate) fn extension_for(mime: &str, file_name: Option<&str>) -> String {
    // Inspect the complete suffix, without host-specific Path parsing that could
    // discard separators within it. The rest of the name is sanitized separately.
    if let Some(extension) = file_name
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension)
    {
        return safe_extension(extension);
    }
    let mime = mime.split(';').next().unwrap_or(mime);
    safe_extension(match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/mp4" => "mp4",
        "video/3gpp" => "3gp",
        "audio/ogg" => "ogg",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/aac" => "aac",
        "audio/wav" => "wav",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        // Split at the first slash so extra slashes remain and are rejected.
        _ => mime.split_once('/').map_or("bin", |(_, subtype)| subtype),
    })
}

/// The most bytes a media file's name keeps before its extension. Linux
/// allows 255 bytes in one name, and it must still fit with a `.` and
/// a validated extension (17 bytes at most), a ` (999)` copy number from
/// `publish_beside` (6), and the hidden staging file's `.` and
/// `.{16 hex digits}.part` (23).
pub(crate) const MAX_STEM_BYTES: usize = 200;

/// Cuts `text` to at most `max` bytes, never inside a character.
pub(crate) fn cut_to_bytes(text: &mut String, max: usize) {
    text.truncate(text.floor_char_boundary(max));
}

/// A document's own name in the reader's download folder, made safe for
/// every platform's file system: no path, no characters Windows refuses, no
/// device names, no leading dot, at most 120 characters and
/// `MAX_STEM_BYTES` bytes before a validated extension. `None` when nothing
/// of the name is left.
pub fn named_media_path(dir: &Path, mime: &str, file_name: &str) -> Option<PathBuf> {
    let extension = extension_for(mime, Some(file_name));
    // Only the last component of whatever path the sender's name holds.
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let mut stem: String = stem
        .chars()
        .map(|c| {
            if c.is_control()
                || crate::safety::disguises(c)
                || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                '_'
            } else {
                c
            }
        })
        .take(120)
        .collect();
    // Chinese, Japanese and Korean characters take three bytes each and emoji
    // four, so 120 of them would not fit.
    cut_to_bytes(&mut stem, MAX_STEM_BYTES);
    let stem = stem
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        return None;
    }
    let device = stem.split('.').next().unwrap_or(stem).to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((device.starts_with("COM") || device.starts_with("LPT"))
            && device.len() == 4
            && device[3..].chars().all(|c| c.is_ascii_digit()));
    let stem = if reserved {
        format!("_{stem}")
    } else {
        stem.to_owned()
    };
    Some(dir.join(format!("{stem}.{extension}")))
}

/// Where message `id`'s attachment lives in `dir`: a digest that tells it
/// from every other message's file, then a readable part (a document keeps
/// its name).
pub fn media_path(
    dir: &Path,
    chat: &str,
    id: &str,
    mime: &str,
    file_name: Option<&str>,
) -> PathBuf {
    slot_media_path(dir, chat, id, None, mime, file_name)
}

/// Where a file derived from message `id` (a motion photo's clip, an audio
/// sticker's sound, a carousel card's picture) lives in the cache: `slot`
/// names which one, kept apart from every message's own file.
pub fn derived_media_path(dir: &Path, chat: &str, id: &str, slot: &str, mime: &str) -> PathBuf {
    slot_media_path(dir, chat, id, Some(slot), mime, None)
}

/// A digest of everything that tells one cached file from another: the
/// chat, the message id, and the derived file's slot. The id is the
/// sender's to choose and `sanitize` folds every other character into `_`,
/// so without it a message sent with another chat's id and document name,
/// or with an id ending in `-motion`, `_audio` or `-card-0`, was saved over
/// that file, and the other message opened the sender's bytes.
pub fn media_key(chat: &str, id: &str, slot: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    // Each part is preceded by its length, so no two lists of parts hash
    // alike; a slot is marked present apart from an empty one.
    for part in [Some(chat), Some(id), slot] {
        match part {
            Some(part) => {
                hasher.update([1]);
                hasher.update((part.len() as u64).to_le_bytes());
                hasher.update(part.as_bytes());
            }
            None => hasher.update([0]),
        }
    }
    hasher.finalize()[..MEDIA_KEY_BYTES]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Bytes of the digest a cached file's name carries: 64 bits, so finding
/// another message's name takes about 2^64 tries.
pub(crate) const MEDIA_KEY_BYTES: usize = 8;

pub fn slot_media_path(
    dir: &Path,
    chat: &str,
    id: &str,
    slot: Option<&str>,
    mime: &str,
    file_name: Option<&str>,
) -> PathBuf {
    let extension = extension_for(mime, file_name);
    let key = media_key(chat, id, slot);
    // The key comes first in every name, at the same place and length, so
    // two names alike share a key, and so the chat, id and slot: no
    // readable part, a document's name included, can spell out another
    // file's key. The readable parts after it can be cut to fit.
    let room = MAX_STEM_BYTES.saturating_sub(key.len() + 1);
    let readable = match file_name.and_then(|name| Path::new(name).file_stem()?.to_str()) {
        Some(name) => {
            let mut id = sanitize(id);
            cut_to_bytes(&mut id, room / 2);
            let mut name = sanitize(name);
            cut_to_bytes(&mut name, room.saturating_sub(id.len() + 1));
            format!("{id}-{name}")
        }
        None => {
            let mut readable = format!("{}-{}", sanitize(chat), sanitize(id));
            if let Some(slot) = slot {
                readable = format!("{readable}-{}", sanitize(slot));
            }
            cut_to_bytes(&mut readable, room);
            readable
        }
    };
    let stem = format!("{key}-{readable}");
    // The stem contains only ASCII alphanumerics, '_' and '-', and the validated
    // extension only alphanumerics and '-'. The single literal dot cannot create
    // a path component, drive prefix or alternate data stream on either OS.
    dir.join(format!("{stem}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_paths_keep_document_names_and_map_mimes() {
        let dir = Path::new("/cache");
        let chat = "1@s.whatsapp.net";
        let name = |path: PathBuf| path.file_name().unwrap().to_str().unwrap().to_owned();
        let key = media_key(chat, "ABC", None);
        assert_eq!(key.len(), 2 * MEDIA_KEY_BYTES);
        assert_eq!(
            name(media_path(dir, chat, "ABC", "image/jpeg", None)),
            format!("{key}-1_s_whatsapp_net-ABC.jpg")
        );
        assert_eq!(
            name(media_path(
                dir,
                chat,
                "ABC",
                "application/pdf",
                Some("tax return.pdf")
            )),
            format!("{key}-ABC-tax_return.pdf")
        );
        assert_eq!(
            name(derived_media_path(dir, chat, "ABC", "motion", "video/mp4")),
            format!(
                "{}-1_s_whatsapp_net-ABC-motion.mp4",
                media_key(chat, "ABC", Some("motion"))
            )
        );
        assert_eq!(extension_for("audio/ogg; codecs=opus", None), "ogg");
        assert_eq!(extension_for("application/x-unknown", None), "x-unknown");
    }

    /// A sender chooses its message ids, and `sanitize` folds everything but
    /// letters and digits into `_`: no id, chat or slot it can pick names
    /// another message's cached file, which the download would replace.
    #[test]
    fn a_sender_cannot_name_another_messages_cached_file() {
        let dir = Path::new("/cache");
        let group = "120363000000000000@g.us";
        let peer = "1@s.whatsapp.net";
        let pdf =
            |chat: &str, id: &str| media_path(dir, chat, id, "application/pdf", Some("report.pdf"));
        // The same id and document name, sent in another chat.
        assert_ne!(pdf(group, "3EB0AA"), pdf(peer, "3EB0AA"));
        // Ids that `sanitize` makes alike.
        assert_ne!(pdf(peer, "3EB0-AA"), pdf(peer, "3EB0_AA"));
        let video = |id: &str| media_path(dir, group, id, "video/mp4", None);
        let derived = |slot: &str| derived_media_path(dir, group, "3EB0AA", slot, "video/mp4");
        // A motion photo's clip, an audio sticker's sound or a card's
        // picture, against a message whose id spells it out.
        for slot in ["motion", "audio", "card-0"] {
            for id in [
                format!("3EB0AA-{slot}"),
                format!("3EB0AA_{}", slot.replace('-', "_")),
            ] {
                assert_ne!(derived(slot), video(&id), "{id}");
            }
        }
        assert_ne!(derived("motion"), video("3EB0AA"));
        assert_ne!(derived("card-0"), derived("card-1"));
        // An empty slot is not the message's own file.
        assert_ne!(derived(""), video("3EB0AA"));
        // A document whose id is the chat's readable name, beside an image
        // whose id is the document's key, the document named after the
        // image's key: with the key at different places in the two layouts,
        // both were `1_s_whatsapp_net-{document key}-{image key}.png`.
        let document_id = "1_s_whatsapp_net";
        let image_id = media_key(peer, document_id, None);
        let image = media_path(dir, peer, &image_id, "image/png", None);
        let name = format!("{}.png", media_key(peer, &image_id, None));
        let document = media_path(dir, peer, document_id, "image/png", Some(&name));
        assert_ne!(document, image);
        // The same message always finds its own file again.
        assert_eq!(pdf(group, "3EB0AA"), pdf(group, "3EB0AA"));
    }

    #[test]
    fn documents_keep_their_names_in_the_download_folder() {
        let dir = Path::new("/downloads");
        let named = |name| named_media_path(dir, "application/pdf", name);
        assert_eq!(
            named("Tax return 2026.pdf"),
            Some(PathBuf::from("/downloads/Tax return 2026.pdf"))
        );
        assert_eq!(
            named("Résumé – Ada.PDF"),
            Some(PathBuf::from("/downloads/Résumé – Ada.pdf"))
        );
        assert_eq!(named("notes"), Some(PathBuf::from("/downloads/notes.pdf")));
        assert_eq!(
            named(r"..\..\evil:name?.pdf"),
            Some(PathBuf::from("/downloads/evil_name_.pdf"))
        );
        assert_eq!(
            named("../../.bashrc.pdf"),
            Some(PathBuf::from("/downloads/bashrc.pdf"))
        );
        assert_eq!(
            named("invoice\u{202E}fdp.scr.pdf"),
            Some(PathBuf::from("/downloads/invoice_fdp.scr.pdf"))
        );
        assert_eq!(named("con.pdf"), Some(PathBuf::from("/downloads/_con.pdf")));
        assert_eq!(
            named("COM1.txt.pdf"),
            Some(PathBuf::from("/downloads/_COM1.txt.pdf"))
        );
        assert_eq!(named("..."), None);
        assert_eq!(named(" .pdf"), None);
        let long = "a".repeat(300) + ".pdf";
        let path = named(&long).unwrap();
        assert_eq!(path.file_name().unwrap().len(), 124);
        for hostile in [
            "../x.pdf",
            r"..\x.pdf",
            "/etc/x.pdf",
            r"C:\x.pdf",
            "a/b/c.pdf",
        ] {
            let path = named(hostile).unwrap();
            assert_eq!(path.parent(), Some(dir), "{hostile}");
        }
    }

    #[test]
    fn media_extensions_reject_path_syntax_and_invalid_values() {
        for extension in [
            "",
            "../",
            "../outside",
            r"..\",
            r"..\outside",
            "/tmp/outside",
            r"\outside",
            "C:outside",
            "C:/outside",
            r"C:\outside",
            r"\\server\share\outside",
            "//server/share/outside",
            "jpg:stream",
            "tar.gz",
            "..jpg",
            ".",
            "..",
            " jpg",
            "jpg ",
            "j pg",
            "jpg\t",
            "jpg\n",
            "jp\0g",
            "pñg",
            "ｐｎｇ",
            "jpg_",
            "12345678901234567",
        ] {
            assert_eq!(safe_extension(extension), "bin", "{extension:?}");
            let mime = format!("application/{extension}");
            assert_eq!(extension_for(&mime, None), "bin", "{mime:?}");
        }
        for mime in ["", "png", "application", "application/"] {
            assert_eq!(extension_for(mime, None), "bin", "{mime:?}");
        }
        for name in [
            "file.",
            "file./outside",
            r"file.\outside",
            r"file.\..\outside",
            "file.C:outside",
            "file.C:/outside",
            r"file.C:\outside",
            r"file.\\host\share",
            "file.jpg:stream",
            "file.jpg ",
            "file.jp g",
            "file.jp\tg",
            "file.jp\ng",
            "file.jp\0g",
            "file.pñg",
            "file.jpg_",
            "file.12345678901234567",
            "file..",
        ] {
            // Invalid filename suffixes must not fall through to a valid MIME.
            assert_eq!(extension_for("image/jpeg", Some(name)), "bin", "{name:?}");
        }
    }

    #[test]
    fn media_extensions_preserve_common_formats_and_length_boundary() {
        for extension in [
            "jpg",
            "jpeg",
            "png",
            "webp",
            "gif",
            "mp4",
            "3gp",
            "ogg",
            "opus",
            "mp3",
            "m4a",
            "aac",
            "wav",
            "pdf",
            "txt",
            "docx",
            "xlsx",
            "zip",
            "x-unknown",
            "1234567890123456",
        ] {
            let uppercase = extension.to_ascii_uppercase();
            assert_eq!(safe_extension(&uppercase), extension);
            assert_eq!(
                extension_for(&format!("application/{uppercase}"), None),
                extension
            );
            assert_eq!(
                extension_for(
                    "application/octet-stream",
                    Some(&format!("file.{uppercase}"))
                ),
                extension
            );
        }
        // Multiple dots in a document's name are fine; only its last suffix is used.
        assert_eq!(
            extension_for("application/gzip", Some("archive.tar.gz")),
            "gz"
        );
        assert_eq!(extension_for("image/jpeg", Some("no-extension")), "jpg");
    }
}
