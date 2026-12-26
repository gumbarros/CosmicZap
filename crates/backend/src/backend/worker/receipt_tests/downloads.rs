//! The media cache and the files it holds.

use super::*;

/// The cache is measured by kind and emptied without touching a download
/// still being written.
#[test]
fn the_media_cache_is_measured_and_emptied_but_not_mid_download() {
    let root = tempfile::tempdir().expect("temp");
    let dir = root.path().join("media");
    assert_eq!(
        measure_media(&dir).expect("an absent cache is empty"),
        crate::model::StorageStats::default()
    );
    std::fs::create_dir_all(dir.join("cards")).expect("dirs");
    for (name, bytes) in [
        ("a.jpg", 10),
        ("b.mp4", 20),
        ("c.webp", 3),
        ("cards/d.pdf", 4),
        (".e.part", 99),
    ] {
        std::fs::write(dir.join(name), vec![0u8; bytes]).expect("write");
    }
    let stats = measure_media(&dir).expect("measured");
    assert_eq!(
        stats.files_total(),
        4,
        "the download in progress is left out"
    );
    assert_eq!(stats.bytes_total(), 37);
    assert_eq!((stats.other, stats.other_bytes), (1, 4));
    clear_media(&dir).expect("cleared");
    assert_eq!(measure_media(&dir).expect("measured").files_total(), 0);
    assert!(
        dir.join(".e.part").exists(),
        "a download still being written stays"
    );
    assert!(dir.join("cards").is_dir(), "the folders stay");
}

/// After the cache is emptied, the archive forgets the files that went,
/// so they download again, and keeps a file in a chosen download folder.
#[tokio::test]
async fn a_cleared_cache_is_forgotten_by_the_archive_only_where_it_was() {
    use crate::model::{Media, MediaState};
    let (mut worker, events, _inbox, _wa) = receipt_tests::worker();
    let elsewhere = tempfile::tempdir().expect("temp");
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).expect("cache");
    let cached = cache.join("photo.jpg");
    let kept = elsewhere.path().join("kept.jpg");
    for (id, path) in [("photo", &cached), ("kept", &kept)] {
        std::fs::write(path, b"jpeg").expect("file");
        let mut picture = incoming(id, 100);
        picture.content = Content::Image {
            motion: None,
            media: Media {
                mime: "image/jpeg".into(),
                size: 4,
                width: None,
                height: None,
                album: None,
                path: None,
                state: MediaState::Idle,
            },
            caption: None,
        };
        worker.store_message(picture, None, None);
        worker
            .archive
            .set_media_path(PEER, id, path)
            .expect("path")
            .expect("row");
    }
    clear_media(&cache).expect("cleared");
    worker
        .handle_command(Command::StorageMeasured {
            stats: Some(measure_media(&cache).expect("measured")),
            token: 7,
            cleared: true,
        })
        .await;
    let path = |id: &str| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("row")
            .content
            .media()
            .and_then(|media| media.path.clone())
    };
    assert_eq!(path("photo"), None, "the cached photo downloads again");
    assert_eq!(
        path("kept"),
        Some(kept.clone()),
        "a chosen folder's file stays"
    );
    assert!(kept.exists());
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::StorageStats { token: 7, cleared: true, stats: Some(stats) }
            if stats.files_total() == 0
    )));
}

/// A duplicate delivery or a history replay reclassifies the same message,
/// and a fresh classification carries no local path. Replacing the row with
/// it dropped the file that is already on the computer, so the bubble went
/// back to offering the download.
#[tokio::test]
async fn a_duplicate_delivery_keeps_the_downloaded_file() {
    use crate::model::{Media, MediaState};
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    let mut picture = incoming("photo", 100);
    picture.content = Content::Image {
        motion: None,
        media: Media {
            mime: "image/jpeg".into(),
            size: 10,
            width: None,
            height: None,
            album: None,
            path: None,
            state: MediaState::Idle,
        },
        caption: None,
    };
    worker.store_message(picture.clone(), None, None);
    let chat = PEER.to_owned();
    let downloaded = std::path::PathBuf::from("/tmp/cosmiczap-photo.jpg");
    worker
        .archive
        .set_media_path(&chat, "photo", &downloaded)
        .expect("path")
        .expect("row");

    // The same message arrives again, as history replay or a redelivery.
    worker.store_message(picture, None, None);

    let stored = worker
        .archive
        .message(&chat, "photo")
        .expect("read")
        .expect("row");
    let Some(media) = stored.content.media() else {
        panic!("the picture is still a picture");
    };
    assert_eq!(
        media.path.as_deref(),
        Some(downloaded.as_path()),
        "the file on the computer survives the replay"
    );

    // And again through history sync, which files messages on its own path.
    let history = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![{
            let mut proto = wa::HistorySyncMsg::default();
            proto.message = MessageField::some({
                let mut proto = wa::WebMessageInfo::default();
                proto.key = MessageField::some({
                    let mut proto = wa::MessageKey::default();
                    proto.id = Some("photo".into());
                    proto.from_me = Some(false);
                    proto
                });
                proto.message = MessageField::some({
                    let mut proto = wa::Message::default();
                    proto.image_message = MessageField::some({
                        let mut proto = wa::message::ImageMessage::default();
                        proto.mimetype = Some("image/jpeg".into());
                        proto.file_length = Some(10);
                        proto
                    });
                    proto
                });
                proto.message_timestamp = Some(100);
                proto
            });
            proto
        }];
        proto
    });
    worker.apply_history(
        ParsedHistory {
            chats: vec![history],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        false,
    );
    let stored = worker
        .archive
        .message(&chat, "photo")
        .expect("read")
        .expect("row");
    assert_eq!(
        stored
            .content
            .media()
            .and_then(|media| media.path.as_deref()),
        Some(downloaded.as_path()),
        "the file on the computer survives history sync"
    );
}
