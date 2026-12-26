//! Names and places of saved media files.

use super::*;

pub(super) fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Reject the whole extension instead of repairing path syntax or truncating it.
/// This alphabet is safe on both Unix and Windows, regardless of the host OS.
pub(super) fn safe_extension(extension: &str) -> String {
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

pub(super) fn extension_for(mime: &str, file_name: Option<&str>) -> String {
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
pub(super) const MAX_STEM_BYTES: usize = 200;

/// Cuts `text` to at most `max` bytes, never inside a character.
pub(super) fn cut_to_bytes(text: &mut String, max: usize) {
    text.truncate(text.floor_char_boundary(max));
}

/// A document's own name in the reader's download folder, made safe for
/// every platform's file system: no path, no characters Windows refuses, no
/// device names, no leading dot, at most 120 characters and
/// `MAX_STEM_BYTES` bytes before a validated extension. `None` when nothing
/// of the name is left.
pub(super) fn named_media_path(dir: &Path, mime: &str, file_name: &str) -> Option<PathBuf> {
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
pub(super) fn media_path(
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
pub(super) fn derived_media_path(
    dir: &Path,
    chat: &str,
    id: &str,
    slot: &str,
    mime: &str,
) -> PathBuf {
    slot_media_path(dir, chat, id, Some(slot), mime, None)
}

/// A digest of everything that tells one cached file from another: the
/// chat, the message id, and the derived file's slot. The id is the
/// sender's to choose and `sanitize` folds every other character into `_`,
/// so without it a message sent with another chat's id and document name,
/// or with an id ending in `-motion`, `_audio` or `-card-0`, was saved over
/// that file, and the other message opened the sender's bytes.
pub(super) fn media_key(chat: &str, id: &str, slot: Option<&str>) -> String {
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
pub(super) const MEDIA_KEY_BYTES: usize = 8;

pub(super) fn slot_media_path(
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
