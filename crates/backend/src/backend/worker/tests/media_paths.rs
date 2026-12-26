//! Names of downloaded files.

use super::*;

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
