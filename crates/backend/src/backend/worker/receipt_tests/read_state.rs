//! Read positions and unread marks, here and on the phone.

use super::*;

fn unread(worker: &Worker) -> u32 {
    worker.archive.chat(PEER).unwrap().unwrap().unread
}

#[test]
fn reading_without_blue_ticks_still_queues_private_sync_and_survives_history() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.store_message(incoming("b", 200), None, None);
    assert_eq!(unread(&worker), 2);
    worker.mark_read(PEER.into(), false);
    assert_eq!(unread(&worker), 0);
    assert_eq!(
        worker.archive.pending_reads().unwrap(),
        vec![(PEER.into(), 200)]
    );
    worker.apply_history(history(2), true);
    assert_eq!(
        unread(&worker),
        0,
        "stale history must not resurrect badges"
    );
    worker.store_message(incoming("late", 150), None, None);
    assert_eq!(unread(&worker), 0, "a delayed read message stays read");
    worker.store_message(incoming("new", 300), None, None);
    worker.apply_history(history(2), false);
    assert_eq!(
        unread(&worker),
        1,
        "paging old history preserves a new unread message"
    );
}

#[tokio::test]
async fn a_failed_read_sync_stays_queued_until_it_succeeds() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.mark_read(PEER.into(), false);
    let now = Instant::now();
    assert!(worker.read_sync.start(PEER, 100, now));
    worker
        .handle_command(Command::ReadSyncFinished {
            chat: PEER.into(),
            through: 100,
            success: false,
        })
        .await;
    assert_eq!(
        worker.archive.pending_reads().unwrap(),
        vec![(PEER.into(), 100)]
    );
    assert!(!worker.read_sync.ready(Instant::now()));
    assert!(!worker.read_sync.start("another-chat", 200, Instant::now()));
    // A new local read stays queued while the shared collection backs off.
    worker.store_message(incoming("b", 200), None, None);
    worker.mark_read(PEER.into(), false);
    assert!(
        worker
            .read_sync
            .start(PEER, 100, now + Duration::from_secs(31))
    );
    worker
        .handle_command(Command::ReadSyncFinished {
            chat: PEER.into(),
            through: 100,
            success: true,
        })
        .await;
    assert_eq!(
        worker.archive.pending_reads().unwrap(),
        vec![(PEER.into(), 200)]
    );
    assert!(worker.read_sync.start(PEER, 200, Instant::now()));
    worker
        .handle_command(Command::ReadSyncFinished {
            chat: PEER.into(),
            through: 200,
            success: true,
        })
        .await;
    assert!(worker.archive.pending_reads().unwrap().is_empty());
    assert!(worker.read_sync.ready(Instant::now()));
}

fn marked(worker: &Worker) -> bool {
    worker.archive.chat(PEER).unwrap().unwrap().marked_unread
}

async fn phone_marks(worker: &mut Worker, read: bool) {
    let event = wa_events::MarkChatAsReadUpdate::builder()
        .jid(PEER.parse().unwrap())
        .timestamp(whatsapp_rust::wacore::time::now_utc())
        .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false))
        .action(Box::new({
            let mut proto = wa::sync_action_value::MarkChatAsReadAction::default();
            proto.read = Some(read);
            proto.message_range = MessageField::none();
            proto
        }))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::MarkChatAsReadUpdate(event)))
        .await;
}

#[tokio::test]
async fn a_chat_marked_unread_on_the_phone_shows_the_empty_dot() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.mark_read(PEER.into(), false);
    phone_marks(&mut worker, false).await;
    assert!(marked(&worker));
    assert_eq!(unread(&worker), 0, "the phone's mark invents no count");
    assert!(
        worker.archive.pending_reads().unwrap().is_empty(),
        "the phone's newer mark replaces a read still waiting to go out"
    );
    phone_marks(&mut worker, true).await;
    assert!(!marked(&worker), "a read on the phone takes the mark off");
}

#[tokio::test]
async fn a_chat_marked_unread_here_reaches_the_phone_and_opening_it_reads_it() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.mark_read(PEER.into(), false);
    worker.archive.finish_read_sync(PEER, i64::MAX).unwrap();
    worker
        .handle_command(Command::MarkUnread(PEER.into()))
        .await;
    assert!(marked(&worker));
    let pending = worker.archive.pending_unreads().unwrap();
    assert_eq!(pending.len(), 1, "the mark waits for the phone");
    let (_, marked_at, through) = pending[0].clone();
    assert_eq!(through, 100, "the mark covers the latest message");
    assert!(
        worker
            .read_sync
            .start_unread(PEER, marked_at, Instant::now())
    );
    worker
        .handle_command(Command::UnreadSyncFinished {
            chat: PEER.into(),
            marked_at,
            success: true,
        })
        .await;
    assert!(worker.archive.pending_unreads().unwrap().is_empty());
    // Opening the chat reads it, and the read goes to the phone even
    // though no message was pending, since that clears the phone's mark.
    worker.mark_read(PEER.into(), false);
    assert!(!marked(&worker));
    assert_eq!(worker.archive.pending_reads().unwrap().len(), 1);
}

#[tokio::test]
async fn a_chat_with_unread_messages_is_not_marked_again() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    assert_eq!(unread(&worker), 1);
    worker
        .handle_command(Command::MarkUnread(PEER.into()))
        .await;
    assert!(!marked(&worker), "a counted chat already reads as unread");
    assert!(worker.archive.pending_unreads().unwrap().is_empty());
}

#[test]
fn a_history_snapshot_carries_the_phones_unread_mark() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let mut chunk = history(0);
    chunk.chats[0].marked_unread = Some(true);
    worker.apply_history(chunk, true);
    assert!(marked(&worker));
    assert_eq!(unread(&worker), 0);
}

#[test]
fn replying_on_the_phone_reads_only_preceding_messages() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.store_message(incoming("old", 100), None, None);
    worker.store_message(incoming("new", 300), None, None);
    worker.store_message(
        Message {
            status: Delivery::Failed,
            ..own_message("failed", 400)
        },
        None,
        None,
    );
    assert_eq!(unread(&worker), 2, "a failed send does not read the chat");
    worker.store_message(own_message("reply", 200), None, None);
    assert_eq!(unread(&worker), 1);
    worker.store_message(own_message("reply2", 400), None, None);
    assert_eq!(unread(&worker), 0);
    worker.store_message(own_message("reply", 200), None, None);
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(400));
    while events.try_recv().is_ok() {}
    worker.store_message(incoming("late", 150), None, None);
    assert_eq!(unread(&worker), 0);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Incoming { notify: true, .. })),
        "a late message does not notify"
    );
}

#[test]
fn delayed_phone_receipts_preserve_newer_unread_messages() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.learn_lid("167650256810092", "4917663430455");
    worker.store_message(incoming("old", 100), None, None);
    worker.store_message(incoming("new", 300), None, None);
    worker.on_receipt(&receipt(PEER_LID, &["old"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 1);
    worker.on_receipt(&receipt(PEER_LID, &["unknown"], ReceiptType::ReadSelf));
    assert_eq!(
        unread(&worker),
        1,
        "an unknown receipt has no known read position"
    );
    worker.on_receipt(&receipt(PEER_LID, &["new"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
}

#[tokio::test]
async fn a_voice_message_played_here_or_on_the_phone_is_kept_as_heard() {
    let (mut worker, events, _inbox, _wa) = worker();
    let status =
        |worker: &Worker, id: &str| worker.archive.message(PEER, id).unwrap().unwrap().status;
    worker.store_message(incoming("phone", 100), None, None);
    worker.store_message(incoming("here", 200), None, None);
    worker.store_message(own_message("ours", 300), None, None);
    while events.try_recv().is_ok() {}

    worker.on_receipt(&receipt(PEER, &["phone"], ReceiptType::PlayedSelf));
    assert_eq!(status(&worker, "phone"), Delivery::Played);
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::MessageUpdated(message) if message.id == "phone"
    )));

    worker
        .handle_command(Command::MarkPlayed {
            chat: PEER.into(),
            message: "here".into(),
            sender: PEER.into(),
            receipts: false,
        })
        .await;
    assert_eq!(
        status(&worker, "here"),
        Delivery::Played,
        "heard here even without sending receipts"
    );

    worker.on_receipt(&receipt(PEER, &["ours"], ReceiptType::PlayedSelf));
    assert_eq!(
        status(&worker, "ours"),
        Delivery::Sent,
        "our own keeps its ticks"
    );

    // Offline, the phone's play can come before its message.
    worker.on_receipt(&receipt(PEER, &["early"], ReceiptType::PlayedSelf));
    worker.store_message(incoming("early", 400), None, None);
    assert_eq!(status(&worker, "early"), Delivery::Played);

    // A replay of the message does not undo it.
    worker.store_message(incoming("phone", 100), None, None);
    assert_eq!(status(&worker, "phone"), Delivery::Played);
}

#[test]
fn rapid_messages_keep_distinct_read_positions_within_the_same_second() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("first", 100), None, None);
    worker.mark_read(PEER.into(), false);
    worker.store_message(incoming("second", 100), None, None);
    worker.store_message(incoming("third", 100), None, None);
    assert_eq!(unread(&worker), 2);
    worker.on_receipt(&receipt(PEER, &["first"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 2);
    worker.on_receipt(&receipt(PEER, &["second"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 1);
    assert_eq!(
        worker.archive.unread_incoming(PEER, 1).unwrap(),
        vec![("third".into(), PEER.into())]
    );
    worker.on_receipt(&receipt(PEER, &["third"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
}

#[test]
fn live_read_self_and_played_self_emit_read_elsewhere() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.store_message(incoming("m1", 100), None, None);
    worker.store_message(incoming("m2", 200), None, None);
    worker.store_message(incoming("m3", 300), None, None);
    while events.try_recv().is_ok() {}

    worker.on_receipt(&receipt(PEER, &["m1"], ReceiptType::ReadSelf));
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::ReadElsewhere {
            chat,
            ids,
            read_through: Some(100),
        } if chat == PEER && ids == &vec!["m1".to_owned()]
    )));

    worker.on_receipt(&receipt(PEER, &["m2"], ReceiptType::PlayedSelf));
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::ReadElsewhere {
            chat,
            ids,
            read_through: Some(200),
        } if chat == PEER && ids == &vec!["m2".to_owned()]
    )));

    // Live receipts still cancel existing pending alerts during history sync.
    worker.set_syncing(true);
    worker.store_message(incoming("m_sync", 250), None, None);
    while events.try_recv().is_ok() {}
    worker.on_receipt(&receipt(PEER, &["m_sync"], ReceiptType::ReadSelf));
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::ReadElsewhere {
            chat,
            ids,
            read_through: Some(250),
        } if chat == PEER && ids == &vec!["m_sync".to_owned()]
    )));
    worker.set_syncing(false);

    let mut offline = receipt(PEER, &["m3"], ReceiptType::ReadSelf);
    offline.offline = true;
    worker.on_receipt(&offline);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ReadElsewhere { .. })),
        "offline receipts do not emit ReadElsewhere"
    );

    worker.on_receipt(&receipt("status@broadcast", &["s1"], ReceiptType::ReadSelf));
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ReadElsewhere { .. })),
        "status receipts stay out of ReadElsewhere"
    );

    worker.store_message(incoming("m4", 400), None, None);
    while events.try_recv().is_ok() {}
    worker.privacy.ready = false;
    worker.on_receipt(&receipt(PEER, &["m4"], ReceiptType::ReadSelf));
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ReadElsewhere { .. })),
        "privacy recovery holds ReadElsewhere back"
    );
}

#[test]
fn a_timer_protocol_timestamp_does_not_hide_a_later_delivered_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("before-timer", 100), None, None);
    let mut notice = incoming("cosmiczap-timer-setting", 400);
    notice.content = Content::DisappearingTimer { seconds: 86_400 };
    worker
        .archive
        .insert_message(&notice, None)
        .expect("timer notice");

    // A phone snapshot can carry the timestamp of a protocol-only timer
    // setting even though it reports no unread real messages.
    let mut snapshot = history(0);
    snapshot.chats[0].last_activity = 400;
    worker.apply_history(snapshot, true);
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(100));

    worker.store_message(incoming("late-delivery", 300), None, None);
    assert_eq!(
        unread(&worker),
        1,
        "the real message is newer than the read position"
    );
}

#[test]
fn a_chat_read_does_not_use_a_timer_notice_as_its_read_position() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("before-timer", 100), None, None);
    let mut notice = incoming("cosmiczap-timer-setting", 400);
    notice.content = Content::DisappearingTimer { seconds: 86_400 };
    worker
        .archive
        .insert_message(&notice, None)
        .expect("timer notice");

    worker.mark_read(PEER.into(), false);
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(100));

    worker.store_message(incoming("late-delivery", 300), None, None);
    assert_eq!(
        unread(&worker),
        1,
        "the real message is newer than the read position"
    );
}

#[test]
fn a_phone_history_snapshot_can_clear_stale_unread_counts() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.store_message(incoming("b", 200), None, None);
    worker.store_message(incoming("new", 300), None, None);
    worker.apply_history(history(0), true);
    assert_eq!(
        unread(&worker),
        1,
        "a read snapshot preserves later arrivals"
    );
    worker.apply_history(history(2), true);
    assert_eq!(
        unread(&worker),
        1,
        "older unread history cannot undo a read snapshot"
    );
}

#[tokio::test]
async fn phone_read_updates_cover_their_range_even_before_history_arrives() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let event = wa_events::MarkChatAsReadUpdate::builder()
        .jid(PEER.parse().unwrap())
        .timestamp(whatsapp_rust::wacore::time::now_utc())
        .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false))
        .action(Box::new({
            let mut proto = wa::sync_action_value::MarkChatAsReadAction::default();
            proto.read = Some(true);
            proto.message_range =
                MessageField::some(whatsapp_rust::message_range(200, None, Vec::new()));
            proto
        }))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::MarkChatAsReadUpdate(event)))
        .await;
    worker.apply_history(history(2), true);
    worker.store_message(incoming("late", 100), None, None);
    worker.store_message(incoming("new", 300), None, None);
    assert_eq!(unread(&worker), 1);
}

#[test]
fn the_phones_read_waits_for_a_message_filed_after_it() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.on_receipt(&receipt(PEER, &["early"], ReceiptType::ReadSelf));
    worker.store_message(incoming("early", 100), None, None);
    assert_eq!(unread(&worker), 0, "the phone had read it");
    worker.store_message(incoming("later", 200), None, None);
    assert_eq!(unread(&worker), 1, "the read covers only its message");
    // The ordinary order still works.
    worker.on_receipt(&receipt(PEER, &["later"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
}

#[test]
fn the_phones_read_waits_for_a_message_from_history() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("new", 300), None, None);
    worker.on_receipt(&receipt(PEER, &["old"], ReceiptType::ReadSelf));
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "old",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.conversation = Some("hi".into());
                proto
            },
            Vec::new(),
            None,
        )];
        proto
    });
    worker.apply_history(
        ParsedHistory {
            chats: vec![parsed],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(100));
    assert_eq!(unread(&worker), 1, "the newer message stays unread");
}

#[test]
fn an_early_read_under_a_privacy_id_follows_its_phone_number() {
    let (mut worker, _events, _inbox, _wa) = worker();
    // Filed under the phone number, read under the unmapped privacy id.
    worker.store_message(incoming("filed", 100), None, None);
    worker.on_receipt(&receipt(
        PEER_LID,
        &["filed", "later"],
        ReceiptType::ReadSelf,
    ));
    assert_eq!(unread(&worker), 1);
    worker.learn_lid("167650256810092", "4917663430455");
    assert_eq!(unread(&worker), 0, "the mapping applies the waiting read");
    worker.store_message(incoming("later", 200), None, None);
    assert_eq!(unread(&worker), 0, "and keeps the other one waiting");
}

/// #276: offline, the phone read a message, reacted to it and marked the
/// chat unread. The read and the mark reach us before the message.
#[tokio::test]
async fn an_early_read_does_not_undo_the_phones_later_unread_mark() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.on_receipt(&receipt(PEER, &["m"], ReceiptType::ReadSelf));
    react_to(&mut worker, "m", ME, "👍", 150_000);
    phone_marks(&mut worker, false).await;
    worker.store_message(incoming("m", 100), None, None);
    assert_eq!(unread(&worker), 0);
    assert!(marked(&worker), "the phone's mark stays, as on the phone");
    assert_eq!(reactions(&worker, "m"), [(ME.into(), "👍".into())]);

    // Filed first, with the read arriving after the mark.
    let (mut worker, _events, _inbox, _wa) = self::worker();
    worker.store_message(incoming("m", 100), None, None);
    phone_marks(&mut worker, false).await;
    worker.on_receipt(&receipt(PEER, &["m"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
    assert!(marked(&worker), "a late read leaves the mark");
    // And a read on the phone after the mark takes it off.
    phone_marks(&mut worker, true).await;
    assert!(!marked(&worker));
}
