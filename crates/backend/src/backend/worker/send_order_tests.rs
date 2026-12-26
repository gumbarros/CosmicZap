
use super::*;
use tokio::sync::oneshot::error::TryRecvError;

#[test]
fn attachments_to_one_chat_go_out_one_after_another() {
    let (mut worker, _, _, _) = receipt_tests::worker();
    let chat: ChatId = "1@s.whatsapp.net".into();
    let (first_waits, first) = worker.send_turn(&chat);
    assert!(first_waits.is_none());
    let (second_waits, _second) = worker.send_turn(&chat);
    let mut second_waits = second_waits.expect("the second waits for the first");
    assert!(matches!(second_waits.try_recv(), Err(TryRecvError::Empty)));
    let (other_waits, _) = worker.send_turn(&"2@s.whatsapp.net".into());
    assert!(other_waits.is_none(), "another chat does not wait");
    first.done.send(()).unwrap();
    assert!(second_waits.try_recv().is_ok());
}

#[test]
fn an_attachment_that_cannot_go_out_lets_the_next_one_go() {
    let (mut worker, _, _, _) = receipt_tests::worker();
    let chat: ChatId = "1@s.whatsapp.net".into();
    let (_, turn) = worker.send_turn(&chat);
    let (next, _) = worker.send_turn(&chat);
    let mut next = next.unwrap();
    let row = crate::archive::tests::message(&chat, "attachment", 100, true);
    // The test worker has no client, so `outbound` gives up and drops `done`.
    worker.outbound(chat, row, Vec::new(), Some(turn));
    assert!(matches!(next.try_recv(), Err(TryRecvError::Closed)));
}

/// The race: the upload finished and its `Command::Outbound` is queued
/// when the reader clicks. The strip has left, so the queued message must
/// not be archived or sent, and the next attachment still gets its turn.
#[test]
fn a_cancel_beats_an_outbound_already_queued() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let chat: ChatId = "1@s.whatsapp.net".into();
    let (_, turn) = worker.send_turn(&chat);
    let (next, _) = worker.send_turn(&chat);
    let mut next = next.unwrap();
    assert!(turn.gate.cancel(), "nothing has committed the send yet");
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).unwrap();
    let cached = cache.join("synthetic-upload.jpg");
    std::fs::write(&cached, b"jpeg").unwrap();
    let mut row = crate::archive::tests::message(&chat, "attachment", 100, true);
    let mut attachment = media(None, None, None, None);
    attachment.path = Some(cached.clone());
    row.content = Content::Image {
        motion: None,
        caption: None,
        media: attachment,
    };
    worker.outbound(chat.clone(), row, Vec::new(), Some(turn));
    assert!(matches!(next.try_recv(), Err(TryRecvError::Closed)));
    assert!(
        worker
            .archive
            .message(&chat, "attachment")
            .unwrap()
            .is_none(),
        "a cancelled attachment is never filed"
    );
    assert!(!cached.exists(), "and its cached copy goes with it");
    assert!(
        events.try_iter().next().is_none(),
        "and nothing is reported"
    );
}

/// The other order: once the worker has committed, a cancel fails, so the
/// window keeps the strip until the send ends instead of claiming a stop.
#[test]
fn a_cancel_after_the_commitment_changes_nothing() {
    let (mut worker, _, _, _) = receipt_tests::worker();
    let chat: ChatId = "1@s.whatsapp.net".into();
    let (_, turn) = worker.send_turn(&chat);
    let gate = turn.gate.clone();
    let row = crate::archive::tests::message(&chat, "attachment", 100, true);
    worker.outbound(chat, row, Vec::new(), Some(turn));
    assert!(!gate.cancel());
    assert!(!gate.is_cancelled());
}

#[test]
fn an_attachment_staged_before_a_sign_out_is_dropped() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let chat: ChatId = "1@s.whatsapp.net".into();
    let (_, turn) = worker.send_turn(&chat);
    let (next, _) = worker.send_turn(&chat);
    let mut next = next.unwrap();
    worker.privacy_generation = worker.privacy_generation.wrapping_add(1);
    let row = crate::archive::tests::message(&chat, "attachment", 100, true);
    worker.outbound(chat.clone(), row, Vec::new(), Some(turn));
    assert!(matches!(next.try_recv(), Err(TryRecvError::Closed)));
    // Dropped before the connection is looked at, so nothing is reported.
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );
    assert!(
        worker
            .archive
            .message(&chat, "attachment")
            .unwrap()
            .is_none()
    );
}
