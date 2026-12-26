//! Profile picture lookups.

use super::*;

/// A forced lookup asks WhatsApp even for a recent picture, while an
/// automatic one waits out the cache.
#[test]
fn a_forced_avatar_lookup_ignores_the_cache_age() {
    let hour = Duration::from_secs(60 * 60);
    assert!(
        !avatar_lookup_due(Some(hour), false),
        "an hour-old picture is still fresh"
    );
    assert!(
        avatar_lookup_due(Some(hour), true),
        "a forced lookup asks anyway"
    );
    assert!(
        avatar_lookup_due(Some(AVATAR_FRESH / 2), true),
        "a forced lookup is due at any age"
    );
    assert!(
        avatar_lookup_due(None, false),
        "an unknown age is looked up"
    );
}

/// A forced lookup waiting for the connection asks WhatsApp when the
/// retry runs, even with a cached copy an hour old.
#[test]
fn a_forced_avatar_lookup_keeps_its_intent_until_it_is_retried() {
    let (mut worker, _events, _, _) = worker();
    let path = worker.avatar_file(PEER, false);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"picture").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 60))
        .unwrap();
    worker.fetch_avatar(PEER.to_owned(), false, true);
    let pending = |worker: &Worker| {
        worker
            .pending_avatars
            .get(&(PEER.to_owned(), false))
            .copied()
    };
    assert!(
        pending(&worker).is_some_and(|pending| pending.force),
        "an offline forced lookup waits with its intent"
    );
    // The retry runs once the link is up. Still offline here, a lookup
    // that keeps the intent queues itself again instead of returning the
    // hour-old picture.
    worker.retry_pending_avatars();
    assert!(
        pending(&worker).is_some_and(|pending| pending.force),
        "the retry stays forced"
    );
}

/// Consecutive failures count toward the fallback, so the retry loop ends
/// with the cached picture instead of asking every tick.
#[tokio::test]
async fn a_picture_lookup_that_keeps_failing_stops_at_the_fallback() {
    let (mut worker, events, _, _) = worker();
    let path = worker.avatar_file(PEER, false);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"picture").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 60))
        .unwrap();
    let mut attempt = 0;
    for _ in 0..3 {
        worker
            .handle_command(Command::AvatarFailed {
                id: PEER.to_owned(),
                full: false,
                force: true,
                attempt,
            })
            .await;
        worker.retry_pending_avatars();
        attempt = worker
            .pending_avatars
            .get(&(PEER.to_owned(), false))
            .map_or(3, |pending| pending.attempts);
    }
    assert!(
        !worker
            .pending_avatars
            .contains_key(&(PEER.to_owned(), false)),
        "the fallback ends the retries"
    );
    let shown: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Avatar { path, .. } => Some(path),
            _ => None,
        })
        .collect();
    assert!(
        shown.contains(&Some(path)),
        "the cached picture is shown for the fallback"
    );
}

/// A downloaded picture is written only when its bytes changed; identical
/// bytes keep the file and refresh only its timestamp.
#[tokio::test]
async fn avatar_downloads_store_only_changed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("avatar.jpg");
    assert!(
        store_avatar(&path, b"first").await.unwrap(),
        "a missing file is new"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 60))
        .unwrap();
    assert!(
        !store_avatar(&path, b"first").await.unwrap(),
        "the same bytes are unchanged"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    assert!(
        std::fs::metadata(&path)
            .unwrap()
            .modified()
            .unwrap()
            .elapsed()
            .unwrap()
            < Duration::from_secs(60),
        "the timestamp is refreshed"
    );
    assert!(
        store_avatar(&path, b"second").await.unwrap(),
        "different bytes changed"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
}

/// A picture past its freshness shows while it is looked up again, and
/// stays for a lookup that cannot run.
#[test]
fn an_old_avatar_shows_before_its_lookup() {
    let (mut worker, events, _, _) = worker();
    let path = worker.avatar_file(PEER, false);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"picture").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - AVATAR_FRESH * 2)
        .unwrap();
    worker.fetch_avatar(PEER.to_owned(), false, false);
    let shown: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Avatar { path, changed, .. } => Some((path, changed)),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        [(Some(path.clone()), false)],
        "the cached picture is shown unchanged"
    );
    // Offline: the lookup waits, and the picture is not taken back.
    assert!(
        worker
            .pending_avatars
            .contains_key(&(PEER.to_owned(), false))
    );
    // An empty file says there is no picture, old or not.
    std::fs::write(&path, b"").unwrap();
    assert_eq!(last_avatar(&path), None);
}
