//! Where downloads and saved files go.

use super::super::download_folders;
use super::*;

/// Saving an attachment into its own folder under its own name keeps its bytes.
#[test]
fn saving_an_attachment_onto_itself_keeps_the_file() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("report.pdf");
    std::fs::write(&source, b"synthetic").unwrap();
    copy_unless_same_file(&source, &source).unwrap();
    assert_eq!(std::fs::read(&source).unwrap(), b"synthetic");
    let spelled = root.path().join(".").join("report.pdf");
    copy_unless_same_file(&source, &spelled).unwrap();
    assert_eq!(std::fs::read(&source).unwrap(), b"synthetic");
    let link = root.path().join("link.pdf");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    copy_unless_same_file(&source, &link).unwrap();
    assert_eq!(std::fs::read(&source).unwrap(), b"synthetic");
    let hard = root.path().join("hard.pdf");
    std::fs::hard_link(&source, &hard).unwrap();
    copy_unless_same_file(&source, &hard).unwrap();
    assert_eq!(std::fs::read(&hard).unwrap(), b"synthetic");
    let other = root.path().join("other.pdf");
    copy_unless_same_file(&source, &other).unwrap();
    assert_eq!(std::fs::read(&other).unwrap(), b"synthetic");
}

/// A save dialog reopens where the last one settled, not in Downloads (#1435).
#[test]
fn a_save_dialog_reopens_where_the_last_one_settled() {
    let save_dir = Arc::new(std::sync::Mutex::new(None));
    assert_eq!(remembered_save_dir(&save_dir), None);
    let expected_fallback =
        directories::UserDirs::new().and_then(|dirs| dirs.download_dir().map(Path::to_path_buf));
    assert_eq!(save_dialog_dir(None), expected_fallback);
    let root = tempfile::tempdir().unwrap();
    let chosen = root.path().join("PDFs");
    std::fs::create_dir(&chosen).unwrap();
    note_save_dir(&save_dir, &chosen);
    assert_eq!(remembered_save_dir(&save_dir), Some(chosen.clone()));
    assert_eq!(
        save_dialog_dir(remembered_save_dir(&save_dir)),
        Some(chosen.clone())
    );
    // The folder a Flatpak is handed for one file is not the one chosen.
    for portal in ["/run/user/1000/doc/a1b2c3d4", "/run/flatpak/doc/a1b2c3d4"] {
        note_save_dir(&save_dir, Path::new(portal));
        assert_eq!(remembered_save_dir(&save_dir), Some(chosen.clone()));
    }
    assert!(!in_document_portal(Path::new("/run/user/1000/other/doc")));
    // A folder that is gone gives way to Downloads.
    std::fs::remove_dir(&chosen).unwrap();
    assert_eq!(
        save_dialog_dir(remembered_save_dir(&save_dir)),
        expected_fallback
    );
}

/// Every account's worker shares the one remembered save folder (#1435).
#[test]
fn the_save_folder_is_shared_across_accounts() {
    assert!(Arc::ptr_eq(&shared_save_dir(), &shared_save_dir()));
}

#[tokio::test]
async fn downloads_use_the_chosen_folder_and_fall_back_to_the_cache() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = std::env::temp_dir().join(format!("cosmiczap-downloads-{}", std::process::id()));
    let chosen = root.join("Downloads/WhatsApp");
    worker
        .handle_command(Command::SetDownloadFolder(Some(chosen.clone())))
        .await;
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    let expected =
        download_folders::account_folder(&chosen, &worker.dirs.id, worker.own.pn.as_deref())
            .join("Alice");
    assert_eq!(worker.download_dir(chat), expected);
    assert!(
        expected.is_dir(),
        "account and chat folders are created when needed"
    );
    assert!(chosen.is_dir(), "the folder is created when needed");
    // A folder that cannot exist, such as one below a file, falls back.
    std::fs::write(root.join("file"), b"").unwrap();
    worker.download_folder = Some(root.join("file/inside"));
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    worker.download_folder = None;
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    let _ = std::fs::remove_dir_all(root);
}

/// Canonical phone and privacy ids name the same destination, including groups.
#[test]
fn download_folders_use_canonical_chat_names() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    worker.learn_lid("9", "200");
    let path = worker.download_dir(chat);
    assert_eq!(path, worker.download_dir("9@lid"));
    assert_eq!(path.file_name().unwrap(), "Alice");

    let group = "100-200@g.us";
    worker.archive.ensure_chat(group, "Family").unwrap();
    assert_eq!(worker.download_dir(group).file_name().unwrap(), "Family");

    // Another chat with the same name gets its own folder beside it.
    let namesake = "300@s.whatsapp.net";
    worker.archive.ensure_chat(namesake, "Alice").unwrap();
    assert_eq!(
        worker.download_dir(namesake).file_name().unwrap(),
        "Alice (2)"
    );
    assert_eq!(worker.download_dir(chat), path);

    // An inaccessible nested chat folder also uses the ordinary cache.
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, b"blocked").unwrap();
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
}

/// The account's folder is its phone number, whichever form of our own
/// identity WhatsApp reports, and the privacy id alone never moves it.
#[test]
fn the_account_download_folder_stays_put_across_identity_forms() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    worker.own.pn = Some("15550001111@s.whatsapp.net".into());
    worker.own.lid = None;
    let first = worker.download_dir(chat);
    assert_eq!(first, root.path().join("+15550001111").join("Alice"));
    worker.own.lid = Some("1001@lid".into());
    assert_eq!(worker.download_dir(chat), first);
    worker.own.pn = Some("15550001111:3@s.whatsapp.net".into());
    assert_eq!(worker.download_dir(chat), first);
}

/// Publication stays beside the destination, preserving names without a cache export.
#[tokio::test]
async fn organized_downloads_publish_once_without_overwriting() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    let dir = worker.download_dir(chat);
    let path = named_media_path(&dir, "application/pdf", "report.pdf").unwrap();
    std::fs::write(&path, b"existing").unwrap();
    let (temporary, file) = temporary_attachment_file(&path).unwrap();
    drop(file);
    std::fs::write(&temporary, b"download").unwrap();
    let published = publish_beside(&temporary, &path).await.unwrap();
    assert_eq!(published, dir.join("report (1).pdf"));
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    assert_eq!(std::fs::read(&published).unwrap(), b"download");
    assert!(!temporary.exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    assert!(!worker.dirs.media_cache_dir().join("report.pdf").exists());
    assert!(
        !worker
            .dirs
            .media_cache_dir()
            .join("report (1).pdf")
            .exists()
    );
}

/// Existing account/chat links must fall back without creating anything outside the root.
#[test]
fn linked_download_directories_use_the_cache() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    let folder =
        download_folders::account_folder(root.path(), &worker.dirs.id, worker.own.pn.as_deref())
            .join("Alice");
    let account = folder.parent().unwrap();
    std::os::unix::fs::symlink(outside.path(), account).unwrap();
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    std::fs::remove_file(account).unwrap();
    std::fs::create_dir(account).unwrap();
    std::os::unix::fs::symlink(outside.path(), &folder).unwrap();
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

/// Selecting an already-used root must not sweep a download started in this session.
#[tokio::test]
async fn chosen_folder_cleanup_runs_once_per_account_and_root() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    let dir =
        download_folders::account_folder(root.path(), &worker.dirs.id, worker.own.pn.as_deref())
            .join("Alice");
    std::fs::create_dir_all(&dir).unwrap();
    let partial = dir.join(".photo.0123456789abcdef.part");
    std::fs::write(&partial, b"old").unwrap();
    worker
        .handle_command(Command::SetDownloadFolder(Some(root.path().to_owned())))
        .await;
    assert!(
        !partial.exists(),
        "a restarted worker clears crash leftovers"
    );
    std::fs::write(&partial, b"active").unwrap();
    worker
        .handle_command(Command::SetDownloadFolder(None))
        .await;
    worker
        .handle_command(Command::SetDownloadFolder(Some(root.path().to_owned())))
        .await;
    assert_eq!(std::fs::read(&partial).unwrap(), b"active");
}

/// A local staging failure switches to a writable cache before any network transfer.
#[tokio::test]
async fn unavailable_staging_uses_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let blocked = root.path().join("blocked");
    std::fs::write(&blocked, b"not a directory").unwrap();
    let path = blocked.join("report.pdf");
    let cache = root.path().join("cache/message.pdf");
    assert!(stage_attachment(&path, None).await.is_err());
    let (actual, temporary, file) = stage_attachment(&path, Some(&cache)).await.unwrap();
    let staged = Staged(temporary.clone());
    assert_eq!(actual, cache);
    assert_eq!(temporary.parent(), cache.parent());
    drop(file);
    drop(staged);
    assert!(!temporary.exists());
    std::fs::write(root.path().join("cache-blocked"), b"blocked").unwrap();
    assert!(
        stage_attachment(&path, Some(&root.path().join("cache-blocked/file")))
            .await
            .is_err()
    );
}

/// A late publication failure preserves the verified bytes in one finished cache file.
#[tokio::test]
async fn failed_publication_uses_verified_bytes_in_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let temporary = root.path().join(".verified.0123456789abcdef.part");
    let staged = Staged(temporary.clone());
    std::fs::write(&temporary, b"verified fixture").unwrap();
    let blocked = root.path().join("blocked");
    std::fs::write(&blocked, b"keep").unwrap();
    let path = blocked.join("report.pdf");
    let cache = root.path().join("cache/message.pdf");
    assert!(
        publish_download(&temporary, &path, true, None)
            .await
            .is_err()
    );
    let saved = publish_download(&temporary, &path, true, Some(&cache))
        .await
        .unwrap();
    assert_eq!(saved, cache);
    assert_eq!(std::fs::read(&saved).unwrap(), b"verified fixture");
    assert_eq!(std::fs::read(&blocked).unwrap(), b"keep");
    drop(staged);
    assert!(!temporary.exists());
    assert_eq!(
        std::fs::read_dir(cache.parent().unwrap()).unwrap().count(),
        1
    );
}
