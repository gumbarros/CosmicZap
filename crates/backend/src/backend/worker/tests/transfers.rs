//! Upload and download progress, limits and staging files.

use super::*;

#[tokio::test]
async fn stalled_attachments_finish_with_a_retryable_error() {
    let result = with_attachment_deadline(
        Duration::from_millis(1),
        std::future::pending::<Result<(), String>>(),
    )
    .await;
    assert_eq!(result.unwrap_err(), "Download timed out");
    assert_eq!(
        with_attachment_deadline(Duration::from_secs(1), async { Ok(42) }).await,
        Ok(42)
    );
}

#[test]
fn a_staging_file_is_removed_when_its_download_ends_unpublished() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let (staging, mut file) = temporary_attachment_file(&path).unwrap();
    // A download dropped between writing and publishing leaves nothing,
    // however it ends; the guard removes the file even then.
    file.write_all(b"half").unwrap();
    drop(file);
    assert!(staging.is_file());
    drop(Staged(staging.clone()));
    assert!(!staging.exists());
}

#[tokio::test]
async fn a_deadline_that_cancels_a_download_removes_its_staging_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let (staging, file) = temporary_attachment_file(&path).unwrap();
    drop(file);
    let held = staging.clone();
    let result: Result<(), String> =
        with_attachment_deadline(Duration::from_millis(1), async move {
            // As in `fetch_attachment`: the guard outlives the writer, and
            // the deadline cancels the future while it is in flight.
            let _staged = Staged(held);
            std::future::pending::<()>().await;
            unreachable!()
        })
        .await;
    assert_eq!(result.unwrap_err(), "Download timed out");
    assert!(!staging.exists());
}

#[tokio::test]
async fn a_published_file_survives_its_staging_removal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let (staging, file) = temporary_attachment_file(&path).unwrap();
    drop(file);
    publish_attachment(&staging, &path).await.unwrap();
    drop(Staged(staging));
    assert!(path.is_file());
}

#[test]
fn limited_writer_never_grows_past_its_cap() {
    let mut writer = LimitedWriter::new(Cursor::new(Vec::new()), 3, None);
    writer.write_all(b"abc").expect("writes through the cap");
    let error = writer
        .write_all(b"d")
        .expect_err("rejects bytes past the cap");
    assert_eq!(error.to_string(), ATTACHMENT_LIMIT_ERROR);
    writer.truncate(0).expect("clears a failed attempt");
    writer
        .seek(SeekFrom::Start(0))
        .expect("rewinds after clearing");
    writer.write_all(b"xyz").expect("can retry after clearing");
}

/// Percents the window hears about, in order.
fn heard(events: &std::sync::mpsc::Receiver<Event>) -> Vec<u64> {
    events
        .try_iter()
        .map(|event| match event {
            Event::UploadEnded { id } => id,
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

fn progress(events: std::sync::mpsc::Sender<Event>) -> Progress {
    Progress::new(events, Waker::default(), |percent, _| Event::UploadEnded {
        id: u64::from(percent),
    })
}

/// A file read a byte at a time tells the window each percent once, and a
/// download of unknown length tells it nothing rather than a guess.
#[test]
fn progress_reports_each_percent_once() {
    let (sender, events) = std::sync::mpsc::channel();
    let mut tracked = progress(sender);
    for done in 0..=1000 {
        tracked.report(done, 1000);
    }
    assert_eq!(heard(&events), (0..=100).collect::<Vec<_>>());
    tracked.report(2000, 1000);
    assert!(heard(&events).is_empty(), "past the end stays at 100");
    tracked.report(5, 0);
    assert!(heard(&events).is_empty(), "an unknown size reports nothing");
}

/// A download sink reports how much of the declared length it holds, and
/// a retry that clears it starts again from nothing.
#[test]
fn limited_writer_reports_what_it_holds() {
    let (sender, events) = std::sync::mpsc::channel();
    let mut writer = LimitedWriter::new(Cursor::new(Vec::new()), 100, Some((progress(sender), 4)));
    writer.write_all(b"ab").expect("writes");
    writer.write_all(b"cd").expect("writes");
    assert_eq!(heard(&events), [50, 100]);
    writer.truncate(0).expect("clears a failed attempt");
    writer.seek(SeekFrom::Start(0)).expect("rewinds");
    writer.write_all(b"a").expect("writes again");
    assert_eq!(heard(&events), [25]);
}

/// An upload attempt that resumes at an offset sends the rest of the
/// ciphertext and counts what went before it.
#[test]
fn counted_upload_resumes_at_its_offset() {
    use std::io::Read;
    use whatsapp_rust::wacore::upload::UploadSource;
    let (sender, events) = std::sync::mpsc::channel();
    let source = Counted {
        data: Arc::new(b"abcd".to_vec()),
        progress: Arc::new(std::sync::Mutex::new(progress(sender))),
        gate: UploadGate::default(),
    };
    let mut rest = Vec::new();
    source
        .reader_from(2)
        .expect("reader")
        .read_to_end(&mut rest)
        .expect("reads");
    assert_eq!(rest, b"cd");
    assert_eq!(heard(&events), [100]);
    let mut none = Vec::new();
    source
        .reader_from(9)
        .expect("reader past the end")
        .read_to_end(&mut none)
        .expect("reads nothing");
    assert!(none.is_empty());
}

/// The time left follows the pace so far, and is not guessed in the
/// first second.
#[test]
fn seconds_left_follow_the_pace() {
    let second = Duration::from_secs(1);
    assert_eq!(seconds_left(second / 2, 10, 90), None, "too early");
    assert_eq!(seconds_left(second * 2, 0, 90), None, "nothing moved yet");
    assert_eq!(seconds_left(second * 2, 10, 90), Some(18));
    assert_eq!(seconds_left(second * 2, 30, 1), Some(1), "rounds up");
}

/// Cancelling an upload stops its next read, and an upload that has
/// ended can no longer be found to cancel.
#[test]
fn a_cancelled_upload_stops_reading() {
    use std::io::Read;
    use whatsapp_rust::wacore::upload::UploadSource;
    let (sender, _events) = std::sync::mpsc::channel();
    let gate = UploadGate::default();
    let uploading = Uploading::new(
        sender,
        Waker::default(),
        gate.clone(),
        "1@s.whatsapp.net".into(),
        "a.pdf".into(),
    );
    let source = Counted {
        data: Arc::new(b"abcd".to_vec()),
        progress: Arc::clone(&uploading.progress),
        gate: uploading.gate.clone(),
    };
    let mut reader = source.reader_from(0).expect("reader");
    let mut byte = [0];
    reader
        .read_exact(&mut byte)
        .expect("reads before cancelling");
    assert!(gate.cancel());
    assert!(uploading.cancelled());
    let error = reader.read(&mut byte).expect_err("stops after cancelling");
    assert_eq!(error.to_string(), UPLOAD_CANCELLED);
}

#[test]
fn the_download_deadline_grows_with_the_file() {
    assert_eq!(attachment_deadline(None), ATTACHMENT_TIMEOUT);
    assert_eq!(attachment_deadline(Some(1024)), ATTACHMENT_TIMEOUT);
    // 64 MiB at the slowest allowed rate takes 512 s more.
    assert_eq!(
        attachment_deadline(Some(ATTACHMENT_DOWNLOAD_LIMIT)),
        ATTACHMENT_TIMEOUT + Duration::from_secs(512)
    );
    let video = attachment_deadline(Some(2 * 1024 * 1024 * 1024));
    assert!(video > Duration::from_secs(4 * 60 * 60), "{video:?}");
}

#[test]
fn attachment_limit_rejects_only_oversized_metadata() {
    assert!(!attachment_is_too_large(None));
    assert!(!attachment_is_too_large(Some(ATTACHMENT_DOWNLOAD_LIMIT)));
    assert!(attachment_is_too_large(Some(ATTACHMENT_DOWNLOAD_LIMIT + 1)));
}

#[test]
fn attachment_staging_files_are_hidden_and_exclusive() {
    let directory = std::env::temp_dir().join(format!(
        "cosmiczap-attachment-staging-{}",
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&directory).expect("creates staging directory");
    let destination = directory.join("photo.jpg");
    let (first_path, first) = temporary_attachment_file(&destination).expect("first file");
    let (second_path, second) = temporary_attachment_file(&destination).expect("second file");
    assert_ne!(first_path, second_path);
    assert!(
        first_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with('.')
    );
    assert!(!destination.exists());
    drop((first, second));
    std::fs::write(&destination, b"complete attachment").expect("writes completed file");
    discard_attachment_staging(&directory);
    assert!(!first_path.exists());
    assert!(!second_path.exists());
    assert_eq!(
        std::fs::read(&destination).expect("reads completed file"),
        b"complete attachment"
    );
    std::fs::remove_dir_all(&directory).expect("removes staging directory");
}
