//! What stays hidden until chat locks are known.

use super::*;

fn unconfirmed(worker: &mut Worker) {
    worker.privacy.ready = false;
    worker.privacy.confirmed = false;
    worker.privacy.reveal_at = Some(Instant::now() + PRIVACY_GRACE);
}

#[test]
fn privacy_recovery_hides_content_until_a_successful_replay() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    unconfirmed(&mut worker);
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    worker.emit_chats();
    assert!(events.try_recv().is_err());
    worker.archive.set_locked_at(PEER, true, 100).unwrap();
    worker.preferences_recovered(0, true, true);
    assert!(worker.privacy.ready);
    assert!(worker.privacy.confirmed);
    assert_eq!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .as_deref(),
        Some("complete")
    );
    let chats = events
        .try_iter()
        .find_map(|event| match event {
            Event::Chats(chats) => Some(chats),
            _ => None,
        })
        .unwrap();
    assert!(chats[0].locked);
}

/// A call that arrives while the lock state is unknown waits, then rings once it is known.
///
/// Emitting it during recovery would take the window with a chat the interface cannot yet
/// judge private, naming a hidden caller. It is withheld instead and re-sent by
/// `reveal_private_content`, so the call still rings rather than being dropped for the whole
/// recovery.
#[test]
fn a_call_withheld_during_privacy_recovery_rings_once_the_locks_are_known() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let call = crate::calls::Call::test_snapshot(PEER);
    let update = call.update();
    worker.call = Some(calls::CallRuntime::new(call, None));
    unconfirmed(&mut worker);
    // The update is withheld: the chat's lock state is not known yet.
    worker.emit(Event::Call(Box::new(update)));
    assert!(events.try_recv().is_err(), "the call waits for the locks");
    // Recovery completes and re-sends it, so a call that arrived mid-recovery still rings.
    worker.preferences_recovered(0, true, true);
    assert!(worker.privacy.ready);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Call(_))),
        "the withheld call is re-sent once the locks are known"
    );
}

/// The Calls page cannot tell a locked chat's calls apart before the
/// locks are known, so the list waits and follows the chats.
#[test]
fn the_call_list_waits_until_lock_state_is_confirmed() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.emit_call_log();
    assert!(events.try_recv().is_err(), "the calls wait for the locks");
    worker.preferences_recovered(0, true, true);
    let sent: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Chats(_) => Some("chats"),
            Event::CallLog { .. } => Some("calls"),
            _ => None,
        })
        .collect();
    assert_eq!(sent, ["chats", "calls"]);
}

/// An album carries private thumbnails and paths, so it waits for the
/// same authorized replay the rest of the archive content waits for.
#[test]
fn an_album_is_withheld_until_lock_state_is_confirmed() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let row = Message {
        chat: PEER.into(),
        ..receipt_tests::own_message("photo", 100)
    };
    worker.archive.insert_message(&row, None).unwrap();
    unconfirmed(&mut worker);
    worker.emit_chat_media(PEER.into(), None);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ChatMedia { .. })),
        "no album is sent while lock state is unknown"
    );
    worker.preferences_recovered(0, false, false);
    worker.emit_chat_media(PEER.into(), None);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::ChatMedia { .. })),
        "the album arrives once lock state is confirmed"
    );
}

/// A chat opened while lock state was still being recovered asked for its
/// messages once; the answer was withheld, and the interface never asked
/// again, so the chat stayed empty until a new message came in (#180).
#[test]
fn transcript_reads_withheld_during_privacy_recovery_are_answered_once_shown() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const GROUP: &str = "120363000000000001@g.us";
    worker.archive.ensure_chat(GROUP, "Fixture group").unwrap();
    for (id, timestamp) in [("first", 100), ("second", 200), ("third", 300)] {
        let row = Message {
            chat: GROUP.into(),
            ..receipt_tests::own_message(id, timestamp)
        };
        worker.archive.insert_message(&row, None).unwrap();
    }
    unconfirmed(&mut worker);
    worker.load_chat(GROUP.into(), None);
    worker.load_chat(GROUP.into(), Some((300, "third".into())));
    worker.load_until(GROUP.into(), "first".into(), (200, "second".into()));
    // Asking twice keeps one read.
    worker.load_chat(GROUP.into(), None);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Messages { .. })),
        "nothing private is sent while lock state is unknown"
    );
    worker.preferences_recovered(0, false, false);
    let pages: Vec<(Vec<String>, bool)> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Messages {
                chat,
                messages,
                older,
                ..
            } if chat == GROUP => Some((
                messages.into_iter().map(|message| message.id).collect(),
                older,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        pages,
        vec![
            (vec!["first".into(), "second".into(), "third".into()], false),
            (vec!["first".into(), "second".into()], true),
            (vec!["first".into()], true),
        ]
    );
    assert!(worker.withheld_pages.is_empty());
}

/// The info panel's listing is private content too: asked for while
/// lock state is unknown, it is answered once content is shown, so the
/// panel does not wait forever (as the transcript did in #180).
#[test]
fn media_listings_withheld_during_privacy_recovery_are_answered_once_shown() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    unconfirmed(&mut worker);
    worker.load_chat_media(PEER.into(), 7);
    worker.load_chat_media(PEER.into(), 7);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ChatShared { .. })),
        "nothing private is sent while lock state is unknown"
    );
    worker.preferences_recovered(0, false, false);
    let answered: Vec<u64> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::ChatShared { request, result } => {
                assert_eq!(result.expect("listed").chat, PEER);
                Some(request)
            }
            _ => None,
        })
        .collect();
    assert_eq!(answered, [7], "asked twice, answered once");
    assert!(worker.withheld_pages.is_empty());
}

/// History toward a replied message that cannot be read answers with
/// one event that carries the error: the chat stops waiting for older
/// history, and the jump that asked hears that error and nothing else,
/// however the window's frames split the events.
#[test]
fn a_failed_read_toward_a_message_answers_with_its_error_in_one_event() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const GROUP: &str = "120363000000000001@g.us";
    worker.archive.ensure_chat(GROUP, "Fixture group").unwrap();
    for (id, timestamp) in [("first", 100), ("second", 200), ("third", 300)] {
        let row = Message {
            chat: GROUP.into(),
            ..receipt_tests::own_message(id, timestamp)
        };
        worker.archive.insert_message(&row, None).unwrap();
    }
    // The target reads; a message between it and the page does not.
    worker
        .archive
        .execute_for_tests("UPDATE messages SET content = x'00' WHERE id = 'second'");
    let _: Vec<_> = events.try_iter().collect();
    for (id, unread) in [
        ("first", "Could not read the chat"),
        ("gone", "This message is not stored on this computer"),
    ] {
        worker.load_until(GROUP.into(), id.into(), (300, "third".into()));
        let answer: Vec<String> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::Messages { chat, .. } if chat == GROUP => Some("page".to_owned()),
                Event::HistoryUnavailable { chat, error } if chat == GROUP => Some(error),
                Event::Error(error) => Some(format!("separate error: {error}")),
                _ => None,
            })
            .collect();
        assert_eq!(answer.len(), 1, "{id}: {answer:?}");
        assert!(answer[0].starts_with(unread), "{id}: {answer:?}");
    }
}

#[test]
fn failed_privacy_recovery_shows_known_state_and_keeps_retrying() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    unconfirmed(&mut worker);
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    worker.archive.set_locked_at(PEER, true, 100).unwrap();
    worker.preferences_recovered(0, false, false);
    assert!(worker.privacy.ready);
    assert!(!worker.privacy.confirmed);
    assert!(worker.privacy.retry > Instant::now());
    assert!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .is_none()
    );
    let events: Vec<_> = events.try_iter().collect();
    let chats = events
        .iter()
        .find_map(|event| match event {
            Event::Chats(chats) => Some(chats),
            _ => None,
        })
        .unwrap();
    assert!(chats[0].locked);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Info(_)))
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Syncing(true)))
    );
    // A second failure warns no further.
    worker.preferences_recovered(0, false, false);
    assert_eq!(worker.privacy.attempts, 2);
}

#[test]
fn partial_settings_recovery_confirms_locks_but_retries_next_start() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.preferences_recovered(0, true, false);
    assert!(worker.privacy.ready);
    assert!(worker.privacy.confirmed);
    assert!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .is_none()
    );
}

#[test]
fn unconfirmed_privacy_shows_content_after_the_grace_period() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.reveal_unconfirmed_after_grace();
    assert!(!worker.privacy.ready);
    assert!(events.try_recv().is_err());
    worker.privacy.reveal_at = Some(Instant::now());
    worker.reveal_unconfirmed_after_grace();
    assert!(worker.privacy.ready);
    assert!(worker.privacy.reveal_at.is_none());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Info(_)))
    );
}

#[test]
fn privacy_recovery_backs_off() {
    assert_eq!(privacy_backoff(1), Duration::from_secs(30));
    assert_eq!(privacy_backoff(2), Duration::from_secs(60));
    assert_eq!(privacy_backoff(4), Duration::from_secs(240));
    assert_eq!(privacy_backoff(40), Duration::from_secs(15 * 60));
}

#[test]
fn stale_privacy_recovery_cannot_expose_a_different_linked_account() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.privacy.recovering = true;
    worker.privacy.generation = 1;
    worker.preferences_recovered(0, true, true);
    assert!(!worker.privacy.ready);
    assert!(worker.privacy.recovering);
    assert!(events.try_recv().is_err());
    assert!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .is_none()
    );
}
