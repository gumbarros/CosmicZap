
use super::*;

fn stored(worker: &Worker, path: &Path) -> Message {
    let mut row = receipt_tests::own_message("file", 100);
    row.edited = true;
    let mut attachment = media(None, None, None, None);
    attachment.path = Some(path.to_owned());
    row.content = Content::Image {
        motion: None,
        caption: None,
        media: attachment,
    };
    worker.archive.insert_message(&row, Some(b"keys")).unwrap();
    row
}

fn path_of(worker: &Worker, row: &Message) -> Option<PathBuf> {
    let row = worker.archive.message(&row.chat, &row.id).unwrap().unwrap();
    row.content.media().unwrap().path.clone()
}

#[tokio::test]
async fn showing_a_missing_attachment_restores_its_download() {
    let (mut worker, _events, mut commands, _) = receipt_tests::worker();
    let gone = worker.dirs.media_cache_dir().join("gone.jpg");
    let row = stored(&worker, &gone);
    worker
        .handle_command(Command::ShowFileInFolder {
            chat: row.chat.clone(),
            message: row.id.clone(),
            path: gone.clone(),
        })
        .await;
    let command = tokio::time::timeout(std::time::Duration::from_secs(2), commands.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&command, Command::AttachmentMissing { chat, message, card: None, path } if chat == &row.chat && message == &row.id && path == &gone)
    );
    worker.handle_command(command).await;
    assert_eq!(path_of(&worker, &row), None);
}

#[test]
fn a_failed_open_gives_the_message_its_download_back() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.privacy_ready = true;
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let gone = cache.join("gone.jpg");
    let row = stored(&worker, &gone);
    worker.attachment_missing(&row.chat, &row.id, None, &gone);
    assert_eq!(path_of(&worker, &row), None);
    let kept = worker.archive.message(&row.chat, &row.id).unwrap().unwrap();
    assert!(kept.edited, "the rest of the message stays");
    assert_eq!(
        worker.archive.raw(&row.chat, &row.id).unwrap().as_deref(),
        Some(b"keys".as_slice()),
        "and the keys to fetch it again"
    );
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::MessageUpdated(_)))
    );
}

#[test]
fn a_revoke_takes_its_cached_file_once_the_batch_commits() {
    let (worker, _, _, _) = receipt_tests::worker();
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let file = cache.join("revoked.jpg");
    std::fs::write(&file, b"jpeg").unwrap();
    let row = stored(&worker, &file);
    let batched = worker.open_batch();
    assert!(batched);
    assert!(worker.revoke_here(&row.chat, &row.id));
    assert!(file.exists(), "a rolled back batch would still point at it");
    worker.close_batch(batched);
    assert!(!file.exists());
    assert_eq!(worker.archive.raw(&row.chat, &row.id).unwrap(), None);
    // Outside a batch the write has committed, so it goes at once.
    let other = cache.join("deleted.jpg");
    std::fs::write(&other, b"jpeg").unwrap();
    let row = stored(&worker, &other);
    assert!(worker.revoke_here(&row.chat, &row.id));
    assert!(!other.exists());
}

/// The interface drops a message's star while its deletion is in flight,
/// so a refused deletion sends the chat's stars again.
#[test]
fn a_refused_revoke_gives_a_starred_message_its_star_back() {
    let (worker, events, _, _) = receipt_tests::worker();
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let file = cache.join("starred.jpg");
    std::fs::write(&file, b"jpeg").unwrap();
    let row = stored(&worker, &file);
    // The starred list leaves out chats it does not know.
    worker.archive.ensure_chat(&row.chat, "Demo").unwrap();
    worker.archive.star(&row.chat, &row.id, 100).unwrap();
    let (_, restore) = worker.start_revoke(&row.chat, &row.id);
    worker.revoke_failed(&row.chat, &row.id, restore, "offline".to_owned());
    let (mut stars, mut list) = (None, None);
    for event in events.try_iter() {
        match event {
            Event::Stars { chat, ids } if chat == row.chat => stars = Some(ids),
            Event::StarredList(rows) => list = Some(rows),
            _ => {}
        }
    }
    let stars = stars.expect("stars sent again");
    assert_eq!(stars, [row.id.as_str()], "the star comes back");
    let list = list.expect("the starred list sent again");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].message.content, row.content, "its row comes back");
}

#[test]
fn our_revoke_keeps_the_file_and_original_until_whatsapp_accepts_it() {
    let (worker, _, _, _) = receipt_tests::worker();
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let file = cache.join("ours.jpg");
    std::fs::write(&file, b"jpeg").unwrap();
    let row = stored(&worker, &file);
    let shown = |worker: &Worker| {
        worker
            .archive
            .message(&row.chat, &row.id)
            .unwrap()
            .unwrap()
            .content
    };
    let raw = |worker: &Worker| worker.archive.raw(&row.chat, &row.id).unwrap();

    // Refused: the message comes back with everything it had.
    let (files, restore) = worker.start_revoke(&row.chat, &row.id);
    assert_eq!(files, vec![file.clone()]);
    assert!(matches!(shown(&worker), Content::Revoked));
    assert_eq!(raw(&worker).as_deref(), Some(b"keys".as_slice()));
    assert!(file.exists());
    worker.revoke_failed(&row.chat, &row.id, restore, "offline".to_owned());
    assert_eq!(shown(&worker), row.content);
    assert!(
        worker
            .archive
            .message(&row.chat, &row.id)
            .unwrap()
            .unwrap()
            .edited
    );
    assert_eq!(raw(&worker).as_deref(), Some(b"keys".as_slice()));
    assert!(file.exists());

    // Accepted: now the file and the original go.
    let (files, _) = worker.start_revoke(&row.chat, &row.id);
    assert!(file.exists());
    worker.revoke_accepted(&row.chat, &row.id, files);
    assert!(matches!(shown(&worker), Content::Revoked));
    assert_eq!(raw(&worker), None);
    assert!(!file.exists());
}

#[test]
fn a_failed_open_repoints_a_moved_file() {
    let (mut worker, _, _, _) = receipt_tests::worker();
    worker.privacy_ready = true;
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let copy = cache.join("moved.jpg");
    std::fs::write(&copy, b"jpeg").unwrap();
    let gone = cache.join("old").join("moved.jpg");
    let row = stored(&worker, &gone);
    worker.attachment_missing(&row.chat, &row.id, None, &gone);
    assert_eq!(path_of(&worker, &row), Some(copy));
}

#[test]
fn only_the_file_still_named_and_really_gone_counts() {
    let (mut worker, _, _, _) = receipt_tests::worker();
    worker.privacy_ready = true;
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let newer = cache.join("newer.jpg");
    std::fs::write(&newer, b"jpeg").unwrap();
    let row = stored(&worker, &newer);
    worker.attachment_missing(&row.chat, &row.id, None, &newer);
    assert_eq!(path_of(&worker, &row).as_ref(), Some(&newer), "it exists");
    let other = cache.join("other.jpg");
    worker.attachment_missing(&row.chat, &row.id, None, &other);
    assert_eq!(path_of(&worker, &row), Some(newer), "another file");
}
