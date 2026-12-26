//! Names of downloaded files.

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

/// Every name a download writes (the file, a numbered copy beside it, and
/// its hidden `.part` staging file) must fit the 255 bytes Linux
/// allow in one name, or the download fails with "File name too long".
#[test]
fn long_document_names_fit_the_file_system() {
    const NAME_MAX: usize = 255;
    let dir = Path::new("/downloads");
    let id = "3EB0C431C26A1916E9A5F2";
    let names = [
        "a".repeat(300) + ".pdf",
        // 3 bytes a character in UTF-8.
        "報告書".repeat(40) + ".pdf",
        // 4 bytes a character in UTF-8.
        "📄".repeat(120) + ".pdf",
    ];
    let mut too_long = Vec::new();
    for name in &names {
        let paths = [
            (
                "cache",
                media_path(dir, "1@s.whatsapp.net", id, "application/pdf", Some(name)),
            ),
            (
                "download folder",
                named_media_path(dir, "application/pdf", name).expect("a name is left"),
            ),
        ];
        for (kind, path) in paths {
            for candidate in [
                path.clone(),
                numbered_path(&path, 999),
                temporary_attachment_path(&numbered_path(&path, 999)),
            ] {
                let bytes = candidate.file_name().unwrap().len();
                if bytes > NAME_MAX {
                    too_long.push(format!(
                        "{kind}: a {}-character name became {bytes} bytes",
                        name.chars().count()
                    ));
                }
            }
        }
    }
    assert!(too_long.is_empty(), "{}", too_long.join("\n"));

    // Cutting never touches the id, so two messages keep two files.
    let long_id = "A".repeat(220);
    for name in [None, Some(names[0].as_str())] {
        let path = |last| {
            media_path(
                dir,
                "1@s.whatsapp.net",
                &format!("{long_id}{last}"),
                "application/pdf",
                name,
            )
        };
        assert_ne!(path('1'), path('2'), "{name:?}");
    }
}

#[test]
fn numbered_copies_follow_the_file_managers() {
    let path = Path::new("/d/report.pdf");
    assert_eq!(numbered_path(path, 0), PathBuf::from("/d/report.pdf"));
    assert_eq!(numbered_path(path, 2), PathBuf::from("/d/report (2).pdf"));
    assert_eq!(
        numbered_path(Path::new("/d/notes"), 1),
        PathBuf::from("/d/notes (1)")
    );
}

#[tokio::test]
async fn a_download_never_replaces_a_file_in_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.pdf");
    std::fs::write(&path, b"mine").unwrap();
    let mut landed = Vec::new();
    for body in [b"first".as_slice(), b"second"] {
        let (temporary, _) = temporary_attachment_file(&path).unwrap();
        std::fs::write(&temporary, body).unwrap();
        landed.push(publish_beside(&temporary, &path).await.unwrap());
        assert!(!temporary.exists());
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    assert_eq!(landed[0], dir.path().join("report (1).pdf"));
    assert_eq!(landed[1], dir.path().join("report (2).pdf"));
    assert_eq!(std::fs::read(&landed[1]).unwrap(), b"second");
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

#[test]
fn media_paths_and_staging_stay_direct_children_for_hostile_metadata() {
    let dir = Path::new("cache").join("media");
    for input in [
        "../",
        "../outside",
        r"..\",
        r"..\outside",
        "/tmp/outside",
        r"C:\outside",
        "C:outside",
        r"\\server\share\outside",
        "jpg:stream",
        "tar.gz",
        "",
        "12345678901234567",
        "pñg",
        "jpg ",
        r"photo.x\..\..\outside",
        "../photo.jpg",
        r"..\photo.jpg",
    ] {
        for name in [None, Some(input)] {
            let path = media_path(&dir, input, input, &format!("image/{input}"), name);
            for candidate in [path.clone(), temporary_attachment_path(&path)] {
                assert_eq!(candidate.parent(), Some(dir.as_path()), "{candidate:?}");
                let relative = candidate.strip_prefix(&dir).unwrap();
                assert_eq!(relative.components().count(), 1);
                // Enforce Windows safety even when these tests run on Unix.
                let filename = relative.to_str().unwrap();
                assert!(
                    filename
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric()
                            || matches!(byte, b'_' | b'-' | b'.')),
                    "{filename:?}"
                );
                assert!(!filename.contains(".."));
                assert!(!filename.ends_with('.'));
            }
            assert_eq!(
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .matches('.')
                    .count(),
                1
            );
        }
    }
}
