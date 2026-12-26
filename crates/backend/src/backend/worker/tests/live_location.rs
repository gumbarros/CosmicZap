//! Live locations, masked ones included.

use super::*;

fn live_position(
    id: &str,
    at: i64,
    sequence: i64,
    latitude: f64,
    quoting: Option<&str>,
) -> (Arc<wa::Message>, MessageInfo) {
    const PEER: &str = super::super::receipt_tests::PEER;
    let message = {
        let mut proto = wa::Message::default();
        proto.live_location_message = MessageField::some({
            let mut proto = wa::message::LiveLocationMessage::default();
            proto.degrees_latitude = Some(latitude);
            proto.degrees_longitude = Some(-0.12);
            proto.sequence_number = Some(sequence);
            proto.jpeg_thumbnail = Some(vec![sequence as u8]);
            proto.context_info = quoting
                .map(|id| {
                    MessageField::some({
                        let mut proto = wa::ContextInfo::default();
                        proto.stanza_id = Some(id.into());
                        proto
                    })
                })
                .unwrap_or_default();
            proto
        });
        proto
    };
    let info = MessageInfo {
        id: id.into(),
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: PEER.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(at).unwrap(),
        ..Default::default()
    };
    (Arc::new(message), info)
}

#[test]
fn live_location_positions_move_one_row_per_share() {
    const PEER: &str = super::super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let start = crate::util::now() - 3_600;
    let ingest = |worker: &mut Worker, position: (Arc<wa::Message>, MessageInfo)| {
        worker.ingest(&position.0, &position.1);
    };
    let rows = |worker: &Worker| worker.archive.messages(PEER, None, 100).unwrap();
    let share = |worker: &Worker| worker.archive.message(PEER, "start").unwrap().unwrap();

    ingest(&mut worker, live_position("start", start, 1, 51.0, None));
    // Positions with ids of their own, named or not, move the share.
    ingest(&mut worker, live_position("p2", start + 60, 2, 51.1, None));
    ingest(
        &mut worker,
        live_position("p3", start + 120, 3, 51.2, Some("start")),
    );
    // A late, older position changes nothing.
    ingest(
        &mut worker,
        live_position("p2-late", start + 130, 2, 51.1, Some("start")),
    );
    assert_eq!(rows(&worker).len(), 1);
    let moved = share(&worker);
    assert_eq!(moved.timestamp, start, "the share keeps its place");
    assert_eq!(moved.thumbnail, Some(vec![3]));
    assert!(matches!(
        moved.content,
        Content::LiveLocation {
            latitude: 51.2,
            sequence: 3,
            updated,
            ..
        } if updated == start + 120
    ));

    // After a long silence, an unnamed position starts a new share.
    ingest(
        &mut worker,
        live_position("again", start + 120 + LIVE_LOCATION_GAP + 1, 1, 52.0, None),
    );
    assert_eq!(rows(&worker).len(), 2);
    assert!(matches!(
        share(&worker).content,
        Content::LiveLocation { latitude: 51.2, .. }
    ));
}

#[test]
fn a_live_location_that_quotes_a_message_does_not_replace_it() {
    const PEER: &str = super::super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let now = crate::util::now();
    let text = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("where are you?".into());
        proto
    };
    let (_, mut info) = live_position("question", now - 60, 0, 0.0, None);
    info.timestamp = whatsapp_rust::wacore::time::from_secs(now - 60).unwrap();
    worker.ingest(&Arc::new(text), &info);
    let (message, info) = live_position("answer", now, 1, 51.0, Some("question"));
    worker.ingest(&message, &info);
    assert!(matches!(
        worker
            .archive
            .message(PEER, "question")
            .unwrap()
            .unwrap()
            .content,
        Content::Text { .. }
    ));
    assert!(matches!(
        worker
            .archive
            .message(PEER, "answer")
            .unwrap()
            .unwrap()
            .content,
        Content::LiveLocation { .. }
    ));
}

/// What the phone sends linked devices in place of a live location: the
/// content is masked, and only the stanza's `mediatype` says what it is.
fn masked_live_location() -> Arc<wa::Message> {
    Arc::new({
        let mut proto = wa::Message::default();
        proto.placeholder_message = MessageField::some({
            let mut proto = wa::message::PlaceholderMessage::default();
            proto.r#type =
                Some(wa::message::placeholder_message::PlaceholderType::MASK_LINKED_DEVICES);
            proto
        });
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(vec![7; 32]);
            proto
        });
        proto
    })
}

fn live_location_info(id: &str, at: i64, source: MessageSource) -> MessageInfo {
    MessageInfo {
        id: id.into(),
        source,
        timestamp: whatsapp_rust::wacore::time::from_secs(at).unwrap(),
        media_type: Some(EncMediaType::LiveLocation),
        ..Default::default()
    }
}

const GROUP: &str = "120363025246125888@g.us";

/// A contact in a chat, our phone in our own chat, and our phone and a
/// member in a group.
fn live_location_sources(worker: &Worker) -> Vec<(&'static str, MessageSource, String)> {
    const PEER: &str = super::super::receipt_tests::PEER;
    let me = worker.me();
    let phone: Jid = me.parse().unwrap();
    vec![
        (
            "contact",
            MessageSource {
                chat: PEER.parse().unwrap(),
                sender: PEER.parse().unwrap(),
                ..Default::default()
            },
            PEER.to_owned(),
        ),
        (
            "self",
            MessageSource {
                chat: phone.clone(),
                sender: phone.clone(),
                is_from_me: true,
                recipient: Some(phone.clone()),
                ..Default::default()
            },
            me.clone(),
        ),
        (
            "group-mine",
            MessageSource {
                chat: GROUP.parse().unwrap(),
                sender: phone.clone(),
                is_from_me: true,
                is_group: true,
                ..Default::default()
            },
            GROUP.to_owned(),
        ),
        (
            "group-member",
            MessageSource {
                chat: GROUP.parse().unwrap(),
                sender: PEER.parse().unwrap(),
                is_group: true,
                ..Default::default()
            },
            GROUP.to_owned(),
        ),
    ]
}

#[test]
fn a_masked_live_location_shows_a_bubble_that_points_to_the_phone() {
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let now = crate::util::now();
    for (id, source, chat) in live_location_sources(&worker) {
        let from_me = source.is_from_me;
        worker.ingest(
            &masked_live_location(),
            &live_location_info(id, now - 600, source),
        );
        let stored = worker
            .archive
            .message(&chat, id)
            .unwrap()
            .unwrap_or_else(|| panic!("{id}: no bubble"));
        assert_eq!(
            stored.content,
            Content::PhoneOnly {
                view_once: false,
                live_location: true,
                once: None,
            },
            "{id}"
        );
        assert_eq!(stored.from_me, from_me, "{id}");
        assert!(
            worker
                .archive
                .chats()
                .unwrap()
                .iter()
                .any(|listed| listed.id == chat),
            "{id}: the chat is listed"
        );
    }
}

#[test]
fn a_masked_live_location_keeps_one_bubble_per_share() {
    const PEER: &str = super::super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let now = crate::util::now();
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    worker.ingest(
        &masked_live_location(),
        &live_location_info("start", now - 600, source()),
    );
    worker.ingest(
        &masked_live_location(),
        &live_location_info("next", now - 540, source()),
    );
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 1);
    // Something said in between ends the share's run of bubbles.
    let mut info = live_location_info("chat", now - 300, source());
    info.media_type = None;
    worker.ingest(
        &Arc::new({
            let mut proto = wa::Message::default();
            proto.conversation = Some("on my way".into());
            proto
        }),
        &info,
    );
    worker.ingest(
        &masked_live_location(),
        &live_location_info("again", now, source()),
    );
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 3);
}

#[test]
fn a_masked_position_marks_the_share_it_cannot_move() {
    const PEER: &str = super::super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let start = crate::util::now() - 600;
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    let ingest = |worker: &mut Worker, position: (Arc<wa::Message>, MessageInfo)| {
        worker.ingest(&position.0, &position.1);
    };
    // Whether the share's card says the phone holds the newer positions.
    let marked = |worker: &Worker| {
        let share = worker.archive.message(PEER, "start").unwrap().unwrap();
        match share.content {
            Content::LiveLocation { newer_on_phone, .. } => newer_on_phone,
            other => panic!("unexpected {other:?}"),
        }
    };
    // Ada shares where she is, and this device reads the position.
    ingest(&mut worker, live_position("start", start, 1, 51.0, None));
    assert!(!marked(&worker));
    // She moves, and the phone keeps the positions to itself.
    worker.ingest(
        &masked_live_location(),
        &live_location_info("masked", start + 60, source()),
    );
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 1);
    assert!(
        marked(&worker),
        "the card says where the newer positions are"
    );
    // A position this device can read takes the notice back.
    ingest(
        &mut worker,
        live_position("p2", start + 120, 2, 51.1, Some("start")),
    );
    let rows = worker.archive.messages(PEER, None, 10).unwrap();
    assert_eq!(rows.len(), 1, "the share keeps its one row");
    assert!(!marked(&worker));
}

/// A history replay of the position a share started with reclassifies
/// the row the archive already holds, and that fresh classification
/// carries no newer readable position. It must not take back the notice
/// that the phone keeps the newer ones; a share the phone reports as
/// finished does.
#[test]
fn a_history_replay_keeps_the_live_location_notice() {
    const PEER: &str = super::super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let start = 1_700_000_000;
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    let (message, info) = live_position("start", start, 1, 51.0, None);
    worker.ingest(&message, &info);
    // The phone keeps the positions that follow to itself.
    worker.ingest(
        &masked_live_location(),
        &live_location_info("masked", start + 60, source()),
    );
    let marked = |worker: &Worker| {
        let share = worker.archive.message(PEER, "start").unwrap().unwrap();
        match share.content {
            Content::LiveLocation { newer_on_phone, .. } => newer_on_phone,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(
        marked(&worker),
        "the card says where the newer positions are"
    );
    let replay = |worker: &mut Worker, finished: bool| {
        worker.apply_history(
            ParsedHistory {
                chats: vec![parse_conversation({
                    let mut proto = wa::Conversation::default();
                    proto.id = PEER.into();
                    proto.messages = vec![{
                        let mut proto = wa::HistorySyncMsg::default();
                        proto.message = MessageField::some({
                            let mut proto = wa::WebMessageInfo::default();
                            proto.key = MessageField::some({
                                let mut proto = wa::MessageKey::default();
                                proto.id = Some("start".into());
                                proto.from_me = Some(false);
                                proto.remote_jid = Some(PEER.into());
                                proto
                            });
                            proto.message = MessageField::some({
                                let mut proto = wa::Message::default();
                                proto.live_location_message = MessageField::some({
                                    let mut proto = wa::message::LiveLocationMessage::default();
                                    proto.degrees_latitude = Some(51.0);
                                    proto.degrees_longitude = Some(-0.12);
                                    proto.sequence_number = Some(1);
                                    proto.time_offset = finished.then_some(600);
                                    proto
                                });
                                proto
                            });
                            proto.message_timestamp = Some(start as u64);
                            proto.final_live_location = if finished {
                                MessageField::some({
                                    let mut proto = wa::message::LiveLocationMessage::default();
                                    proto.degrees_latitude = Some(51.0);
                                    proto.degrees_longitude = Some(-0.12);
                                    proto.sequence_number = Some(1);
                                    proto.time_offset = Some(600);
                                    proto
                                })
                            } else {
                                MessageField::default()
                            };
                            proto
                        });
                        proto
                    }];
                    proto
                })],
                push_names: Vec::new(),
                lids: Vec::new(),
                stickers: Vec::new(),
            },
            true,
        );
    };
    // The same unfinished position, replayed.
    replay(&mut worker, false);
    assert!(
        marked(&worker),
        "a replay with no newer readable position keeps the notice"
    );
    // The same position, this time as the share's last one.
    replay(&mut worker, true);
    assert!(
        !marked(&worker),
        "a share the phone reports as finished takes the notice back"
    );
}

/// A masked event that arrives out of order, older than the position the
/// card already shows, says nothing about the positions the phone keeps.
#[test]
fn an_out_of_order_masked_event_does_not_mark_the_card() {
    const PEER: &str = super::super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let start = crate::util::now() - 600;
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    let ingest = |worker: &mut Worker, position: (Arc<wa::Message>, MessageInfo)| {
        worker.ingest(&position.0, &position.1);
    };
    // Ada shares where she is, and this device reads both positions.
    ingest(&mut worker, live_position("start", start, 1, 51.0, None));
    ingest(
        &mut worker,
        live_position("p2", start + 300, 2, 51.1, Some("start")),
    );
    // A masked event from before that position arrives late.
    worker.ingest(
        &masked_live_location(),
        &live_location_info("masked", start + 60, source()),
    );
    let share = worker.archive.message(PEER, "start").unwrap().unwrap();
    assert!(
        matches!(
            share.content,
            Content::LiveLocation {
                newer_on_phone: false,
                updated,
                ..
            } if updated == start + 300
        ),
        "the card keeps the newer readable position: {:?}",
        share.content
    );
}

#[test]
fn other_masked_messages_say_they_are_on_the_phone() {
    const PEER: &str = super::super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let mut info = live_location_info(
        "masked",
        crate::util::now(),
        MessageSource {
            chat: PEER.parse().unwrap(),
            sender: PEER.parse().unwrap(),
            ..Default::default()
        },
    );
    info.media_type = None;
    worker.ingest(&masked_live_location(), &info);
    assert_eq!(
        worker
            .archive
            .message(PEER, "masked")
            .unwrap()
            .unwrap()
            .content,
        Content::PhoneOnly {
            view_once: false,
            live_location: false,
            once: None,
        }
    );
}

#[test]
fn a_live_location_from_our_phone_shows_its_card() {
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let now = crate::util::now();
    let live = {
        let mut proto = wa::Message::default();
        proto.live_location_message = MessageField::some({
            let mut proto = wa::message::LiveLocationMessage::default();
            proto.degrees_latitude = Some(41.9028);
            proto.degrees_longitude = Some(12.4964);
            proto.accuracy_in_meters = Some(12);
            proto.sequence_number = Some(1);
            proto.jpeg_thumbnail = Some(vec![0xff, 0xd8]);
            proto
        });
        proto
    };
    for (id, source, chat) in live_location_sources(&worker) {
        // Our phone wraps what it sent for its linked devices.
        let message = if source.is_from_me {
            {
                let mut proto = wa::Message::default();
                proto.device_sent_message = MessageField::some({
                    let mut proto = wa::message::DeviceSentMessage::default();
                    proto.destination_jid = Some(chat.clone());
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.ephemeral_message = MessageField::some({
                            let mut proto = wa::message::FutureProofMessage::default();
                            proto.message = MessageField::some(live.clone());
                            proto
                        });
                        proto
                    });
                    proto
                });
                proto
            }
        } else {
            live.clone()
        };
        let mut info = live_location_info(id, now - 60, source);
        info.media_type = None;
        worker.ingest(&Arc::new(message), &info);
        let stored = worker.archive.message(&chat, id).unwrap().unwrap();
        assert!(
            matches!(
                stored.content,
                Content::LiveLocation {
                    latitude: 41.9028,
                    ..
                }
            ),
            "{id}: {:?}",
            stored.content
        );
    }
}

#[test]
fn our_phones_unreadable_messages_leave_a_placeholder() {
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
    let now = crate::util::now();
    for (id, source, chat) in live_location_sources(&worker) {
        let from_me = source.is_from_me;
        let mut info = live_location_info(id, now - 60, source);
        info.media_type = None;
        worker.ingest_undecryptable(
            &info,
            wa_events::UnavailableType::Unknown,
            wa_events::DecryptFailMode::Show,
        );
        let stored = worker.archive.message(&chat, id).unwrap().unwrap();
        assert!(
            matches!(stored.content, Content::Unsupported { .. }),
            "{id}"
        );
        assert_eq!(stored.from_me, from_me, "{id}");
    }
    // A copy that names its live location says so, and the real content
    // replaces the placeholder once the phone resends it.
    let me = worker.me();
    let (_, self_chat, _) = live_location_sources(&worker).swap_remove(1);
    worker.ingest_undecryptable(
        &live_location_info("unreadable", now, self_chat.clone()),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    assert_eq!(
        worker
            .archive
            .message(&me, "unreadable")
            .unwrap()
            .unwrap()
            .content,
        Content::PhoneOnly {
            view_once: false,
            live_location: true,
            once: None,
        }
    );
    let (message, _) = live_position("unreadable", now, 1, 45.0, None);
    let mut info = live_location_info("unreadable", now, self_chat.clone());
    info.unavailable_request_id = Some("pdo".into());
    worker.ingest(&message, &info);
    assert!(matches!(
        worker
            .archive
            .message(&me, "unreadable")
            .unwrap()
            .unwrap()
            .content,
        Content::LiveLocation { latitude: 45.0, .. }
    ));
    // Internal traffic the sender asked not to show stays hidden.
    worker.ingest_undecryptable(
        &live_location_info("hidden", now, self_chat),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Hide,
    );
    assert!(worker.archive.message(&me, "hidden").unwrap().is_none());
}

#[test]
fn history_reports_a_finished_live_location_as_ended() {
    let last = {
        let mut proto = wa::message::LiveLocationMessage::default();
        proto.degrees_latitude = Some(48.1);
        proto.degrees_longitude = Some(11.6);
        proto.sequence_number = Some(9);
        proto.time_offset = Some(600);
        proto
    };
    let content = finished_live_location(&last, 1_000);
    assert!(matches!(
        content,
        Content::LiveLocation {
            latitude: 48.1,
            sequence: 9,
            ended: true,
            updated: 1_600,
            ..
        }
    ));
}
