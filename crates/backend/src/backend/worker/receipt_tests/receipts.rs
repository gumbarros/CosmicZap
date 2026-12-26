//! Receipts, server acks and the ticks they move.

use super::*;

#[test]
fn group_checks_wait_for_every_recipient_and_do_not_read_earlier_messages() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let other = "12025550123@s.whatsapp.net";
    worker.archive.ensure_chat(group, "Group").unwrap();
    worker
        .archive
        .set_group_info(
            group,
            None,
            &[ME.into(), PEER_LID.into(), other.into()],
            false,
        )
        .unwrap();
    for (id, timestamp) in [("old", 100), ("new", 200)] {
        worker.store_message(
            Message {
                chat: group.into(),
                ..own_message(id, timestamp)
            },
            None,
            None,
        );
        assert!(worker.save_group_recipients(
            group,
            id,
            &[ME.into(), PEER_LID.into(), other.into()]
        ));
    }
    let send = |worker: &mut Worker, sender: &str, kind| {
        let mut receipt = receipt(group, &["new"], kind);
        receipt.source.sender = sender.parse().unwrap();
        receipt.source.is_group = true;
        worker.on_receipt(&receipt);
    };
    let status = |worker: &Worker, id| worker.archive.message(group, id).unwrap().unwrap().status;
    send(&mut worker, PEER_LID, ReceiptType::Read);
    send(&mut worker, ME, ReceiptType::Read);
    send(&mut worker, "12025550999@s.whatsapp.net", ReceiptType::Read);
    assert_eq!(status(&worker, "new"), Delivery::Sent);
    // A new alias or device is not another reader. Learning a mapping after
    // the first receipt must also merge its saved audience entry.
    worker.learn_lid("167650256810092", "4917663430455");
    send(&mut worker, PEER, ReceiptType::Read);
    send(
        &mut worker,
        "4917663430455:2@s.whatsapp.net",
        ReceiptType::Read,
    );
    assert_eq!(status(&worker, "new"), Delivery::Sent);
    send(&mut worker, other, ReceiptType::Delivered);
    assert_eq!(status(&worker, "new"), Delivery::Delivered);
    // Departures and joins do not rewrite the message's original audience.
    worker
        .archive
        .set_group_info(group, None, &[ME.into(), PEER.into()], false)
        .unwrap();
    send(&mut worker, PEER, ReceiptType::Read);
    assert_eq!(status(&worker, "new"), Delivery::Delivered);
    send(&mut worker, other, ReceiptType::Read);
    assert_eq!(status(&worker, "new"), Delivery::Read);
    assert_eq!(status(&worker, "old"), Delivery::Sent);
    send(&mut worker, PEER, ReceiptType::Delivered);
    assert_eq!(status(&worker, "new"), Delivery::Read);
}

#[test]
fn receipts_that_outrun_a_message_sent_elsewhere_still_move_its_ticks() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let now = crate::util::now();
    worker.store_message(own_message("before", now - 60), None, None);
    worker
        .archive
        .set_status(PEER, "before", Delivery::Delivered, now - 50)
        .unwrap();
    worker.on_receipt(&receipt(PEER, &["phone"], ReceiptType::Delivered));
    worker.on_receipt(&receipt(PEER, &["phone"], ReceiptType::Read));
    let (message, info) = sent_elsewhere(PEER, "phone", now);
    worker.ingest(&message, &info);
    let stored = worker.archive.message(PEER, "phone").unwrap().unwrap();
    assert_eq!(stored.status, Delivery::Read);
    assert!(stored.read_at.is_some() && stored.delivered_at.is_some());
    // As with a live read receipt, the earlier message was read too.
    assert_eq!(
        worker
            .archive
            .message(PEER, "before")
            .unwrap()
            .unwrap()
            .status,
        Delivery::Read
    );
}

#[tokio::test]
async fn a_group_message_sent_elsewhere_takes_the_current_members_as_its_audience() {
    let (mut worker, events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let other = "12025550123@s.whatsapp.net";
    let now = crate::util::now();
    worker.archive.ensure_chat(group, "Group").unwrap();
    worker
        .archive
        .set_group_info(group, None, &[ME.into(), PEER.into(), other.into()], false)
        .unwrap();
    let send = |worker: &mut Worker, sender: &str, alt: Option<&str>, kind| {
        let mut receipt = receipt(group, &["phone"], kind);
        receipt.source.sender = sender.parse().unwrap();
        receipt.source.sender_alt = alt.map(|alt| alt.parse().unwrap());
        receipt.source.is_group = true;
        worker.on_receipt(&receipt);
    };
    // A privacy-id reader, before the message itself arrives.
    send(&mut worker, PEER_LID, Some(PEER), ReceiptType::Read);
    let (message, info) = sent_elsewhere(group, "phone", now);
    worker.ingest(&message, &info);
    let status = |worker: &Worker| {
        worker
            .archive
            .message(group, "phone")
            .unwrap()
            .unwrap()
            .status
    };
    assert_eq!(status(&worker), Delivery::Sent);
    worker
        .handle_command(Command::WatchReceipts(Some((group.into(), "phone".into()))))
        .await;
    let latest = |events: &std::sync::mpsc::Receiver<Event>| {
        events
            .try_iter()
            .filter_map(|event| match event {
                Event::Receipts(receipts) => Some(receipts),
                _ => None,
            })
            .last()
            .expect("receipts")
    };
    let receipts = latest(&events);
    assert!(receipts.audience_known());
    assert_eq!(receipts.read().len(), 1);
    assert_eq!(
        receipts.read()[0].id,
        PEER,
        "the privacy id maps to the number"
    );
    assert_eq!(receipts.remaining(), 1);
    send(&mut worker, other, None, ReceiptType::Delivered);
    let receipts = latest(&events);
    assert_eq!(receipts.delivered()[0].id, other);
    assert_eq!(receipts.remaining(), 0);
    assert_eq!(status(&worker), Delivery::Delivered);
    send(&mut worker, other, None, ReceiptType::Read);
    assert_eq!(status(&worker), Delivery::Read);
    assert_eq!(latest(&events).read().len(), 2);
    worker.handle_command(Command::WatchReceipts(None)).await;
    send(&mut worker, other, None, ReceiptType::Played);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Receipts(_))),
        "a closed dialog is not followed"
    );
}

#[test]
fn partial_group_history_receipts_do_not_override_the_phone_aggregate() {
    use wa::web_message_info::Status;
    let parsed = |chat: &str, status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = chat.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("history".into());
                        proto.from_me = Some(true);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.conversation = Some("hello".into());
                        proto
                    });
                    proto.status = Some(status);
                    proto.user_receipt = vec![{
                        let mut proto = wa::UserReceipt::default();
                        proto.user_jid = PEER.into();
                        proto.read_timestamp = Some(123);
                        proto
                    }];
                    proto
                });
                proto
            }];
            proto
        })
    };
    assert_eq!(
        parsed("123-456@g.us", Status::SERVER_ACK).messages[0].status,
        Delivery::Sent
    );
    assert_eq!(
        parsed("123-456@g.us", Status::DELIVERY_ACK).messages[0].status,
        Delivery::Delivered
    );
    assert_eq!(
        parsed("123-456@g.us", Status::READ).messages[0].status,
        Delivery::Read
    );
    assert_eq!(
        parsed(PEER, Status::SERVER_ACK).messages[0].status,
        Delivery::Read
    );
}

#[test]
fn history_keeps_their_voice_message_played_on_the_phone() {
    use wa::web_message_info::Status;
    let parsed = |status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("voice".into());
                        proto.from_me = Some(false);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.audio_message = MessageField::some({
                            let mut proto = wa::message::AudioMessage::default();
                            proto.ptt = Some(true);
                            proto
                        });
                        proto
                    });
                    proto.status = Some(status);
                    proto
                });
                proto
            }];
            proto
        })
        .messages[0]
            .status
    };
    assert_eq!(parsed(Status::PLAYED), Delivery::Played);
    assert_eq!(parsed(Status::READ), Delivery::None);
    assert_eq!(parsed(Status::DELIVERY_ACK), Delivery::None);
}

#[test]
fn history_tells_the_transcript_of_a_voice_message_played_since() {
    use wa::web_message_info::Status;
    let (mut worker, events, _inbox, _wa) = worker();
    let entry = |status| {
        let mut entry = history_entry(
            PEER,
            "voice",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.audio_message = MessageField::some({
                    let mut proto = wa::message::AudioMessage::default();
                    proto.ptt = Some(true);
                    proto
                });
                proto
            },
            Vec::new(),
            None,
        );
        entry.message.as_option_mut().unwrap().status = Some(status);
        entry
    };
    file_history_entries(&mut worker, vec![entry(Status::DELIVERY_ACK)]);
    while events.try_recv().is_ok() {}
    // A replay that says the phone played it updates the row on screen.
    file_history_entries(&mut worker, vec![entry(Status::PLAYED)]);
    let told = std::iter::from_fn(|| events.try_recv().ok()).any(|event| {
        matches!(event, Event::MessageUpdated(message)
                if message.id == "voice" && message.status == Delivery::Played)
    });
    assert!(
        told,
        "the played voice message was not sent to the transcript"
    );
}

#[test]
fn history_receipts_date_direct_ticks_and_fill_group_message_info() {
    use wa::web_message_info::Status;
    let conversation = |chat: &str, status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = chat.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("history".into());
                        proto.from_me = Some(true);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.conversation = Some("hello".into());
                        proto
                    });
                    proto.message_timestamp = Some(90);
                    proto.status = Some(status);
                    proto.user_receipt = vec![{
                        let mut proto = wa::UserReceipt::default();
                        proto.user_jid = PEER.into();
                        proto.receipt_timestamp = Some(100);
                        proto.read_timestamp = Some(123);
                        proto
                    }];
                    proto
                });
                proto
            }];
            proto
        })
    };
    let group = "123-456@g.us";
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.apply_history(
        ParsedHistory {
            chats: vec![
                conversation(PEER, Status::DELIVERY_ACK),
                conversation(group, Status::DELIVERY_ACK),
            ],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    let direct = worker.archive.message(PEER, "history").unwrap().unwrap();
    assert_eq!(direct.delivered_at, Some(100));
    let grouped = worker.archive.message(group, "history").unwrap().unwrap();
    assert_eq!(grouped.status, Delivery::Delivered, "the phone's aggregate");
    assert_eq!(grouped.read_at, None);
    let receipts = worker.archive.receipts(group, "history").unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].id, PEER);
    assert!(!receipts[0].expected, "a partial list is not the audience");
    assert_eq!(receipts[0].read_at, Some(123));
}

#[test]
fn a_zero_history_receipt_time_neither_reads_nor_dates_a_message() {
    use wa::web_message_info::Status;
    let conversation = |id: &str, status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some(id.into());
                        proto.from_me = Some(true);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.conversation = Some("hello".into());
                        proto
                    });
                    proto.message_timestamp = Some(90);
                    proto.status = Some(status);
                    proto.user_receipt = vec![{
                        let mut proto = wa::UserReceipt::default();
                        proto.user_jid = PEER.into();
                        proto.receipt_timestamp = Some(100);
                        proto.read_timestamp = Some(0);
                        proto
                    }];
                    proto
                });
                proto
            }];
            proto
        })
    };
    // A contact who hides read receipts: the phone says delivered.
    let hidden = conversation("hidden", Status::DELIVERY_ACK);
    assert_eq!(hidden.messages[0].status, Delivery::Delivered);
    let (mut worker, _events, _inbox, _wa) = worker();
    let mut chats = vec![hidden];
    // The phone says read, but the receipt carries no read time.
    chats[0]
        .messages
        .extend(conversation("read", Status::READ).messages);
    worker.apply_history(
        ParsedHistory {
            chats,
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    let hidden = worker.archive.message(PEER, "hidden").unwrap().unwrap();
    assert_eq!(hidden.status, Delivery::Delivered);
    assert_eq!(hidden.read_at, None);
    assert_eq!(hidden.delivered_at, Some(100));
    let read = worker.archive.message(PEER, "read").unwrap().unwrap();
    assert_eq!(read.status, Delivery::Read);
    assert_eq!(
        read.read_at, None,
        "\"Message info\" says the time was not recorded"
    );
}

#[test]
fn unknown_or_disabled_account_privacy_never_permits_receipts() {
    use whatsapp_rust::wacore::iq::privacy::{
        PrivacyCategory, PrivacySetting, PrivacySettingsResponse, PrivacyValue,
    };
    let mut settings = PrivacySettingsResponse {
        settings: Vec::new(),
    };
    assert!(!account_allows_receipts(&settings));
    settings.settings.push(PrivacySetting {
        category: PrivacyCategory::ReadReceipts,
        value: PrivacyValue::None,
    });
    assert!(!account_allows_receipts(&settings));
    settings.settings[0].value = PrivacyValue::All;
    assert!(account_allows_receipts(&settings));
    settings.settings[0].value = PrivacyValue::None;
    assert!(
        !account_allows_receipts(&settings),
        "a phone privacy change takes effect without reconnecting"
    );
}

#[test]
fn the_first_server_ack_restamps_our_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    // Our clock is ahead: the message was stamped 200 before the server answered.
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("mine", 200)
        },
        None,
        None,
    );
    let ack = |id: &str, class: &str, at: i64| {
        wa_events::ServerAck::builder()
            .id(id.to_owned())
            .class(class.to_owned())
            .timestamp(whatsapp_rust::wacore::time::from_secs(at).unwrap())
            .build()
    };
    let stamp =
        |worker: &Worker, id: &str| worker.archive.message(PEER, id).unwrap().unwrap().timestamp;
    worker.server_ack(&ack("mine", "message", 140));
    assert_eq!(stamp(&worker, "mine"), 140);
    // A resend is acked again, later; the first ack already placed it.
    worker.server_ack(&ack("mine", "message", 500));
    assert_eq!(stamp(&worker, "mine"), 140);
    // An ack for another kind of stanza never moves a message.
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("other", 300)
        },
        None,
        None,
    );
    worker.server_ack(&ack("other", "receipt", 90));
    assert_eq!(stamp(&worker, "other"), 300);
}

#[test]
fn an_ack_without_a_time_leaves_our_message_waiting_for_one() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("mine", 200)
        },
        None,
        None,
    );
    let untimed = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .build();
    worker.server_ack(&untimed);
    let timed = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .timestamp(whatsapp_rust::wacore::time::from_secs(140).unwrap())
        .build();
    worker.server_ack(&timed);
    assert_eq!(
        worker
            .archive
            .message(PEER, "mine")
            .unwrap()
            .unwrap()
            .timestamp,
        140
    );
}

#[test]
fn an_error_ack_leaves_our_message_at_its_time() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("mine", 200)
        },
        None,
        None,
    );
    let refused = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .timestamp(whatsapp_rust::wacore::time::from_secs(140).unwrap())
        .error("479".to_owned())
        .build();
    worker.server_ack(&refused);
    assert_eq!(
        worker
            .archive
            .message(PEER, "mine")
            .unwrap()
            .unwrap()
            .timestamp,
        200
    );
    // The refused ack did not drop the entry: a plain ack still places it.
    let timed = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .timestamp(whatsapp_rust::wacore::time::from_secs(140).unwrap())
        .build();
    worker.server_ack(&timed);
    assert_eq!(
        worker
            .archive
            .message(PEER, "mine")
            .unwrap()
            .unwrap()
            .timestamp,
        140
    );
}

#[test]
fn a_read_receipt_from_the_peers_privacy_id_moves_our_messages() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "R").expect("chat");
    for (id, when) in [("A1", 100), ("A2", 200), ("A3", 300)] {
        worker
            .archive
            .insert_message(&own_message(id, when), None)
            .expect("stored");
    }
    worker.learn_lid("167650256810092", "4917663430455");
    worker.on_receipt(&receipt(PEER_LID, &["A2"], ReceiptType::Read));
    let status = |id: &str| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("row")
            .status
    };
    assert_eq!(status("A2"), Delivery::Read, "the named message");
    assert_eq!(status("A1"), Delivery::Read, "and everything before it");
    assert_eq!(status("A3"), Delivery::Sent, "not what came after");
}

#[test]
fn inactive_counts_as_delivered_and_sender_only_in_the_chat_with_ourselves() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "R").expect("chat");
    worker.archive.ensure_chat(ME, "Me").expect("chat");
    worker
        .archive
        .insert_message(&own_message("C1", 100), None)
        .expect("stored");
    let mut to_self = own_message("S1", 100);
    to_self.chat = ME.into();
    worker
        .archive
        .insert_message(&to_self, None)
        .expect("stored");
    worker.on_receipt(&receipt(PEER, &["C1"], ReceiptType::Inactive));
    assert_eq!(
        worker
            .archive
            .message(PEER, "C1")
            .expect("read")
            .expect("row")
            .status,
        Delivery::Delivered,
        "an inactive device still received it"
    );
    worker.on_receipt(&receipt(PEER, &["C1"], ReceiptType::Sender));
    assert_eq!(
        worker
            .archive
            .message(PEER, "C1")
            .expect("read")
            .expect("row")
            .status,
        Delivery::Delivered,
        "our own other device says nothing about the peer"
    );
    worker.on_receipt(&receipt(ME, &["S1"], ReceiptType::Sender));
    assert_eq!(
        worker
            .archive
            .message(ME, "S1")
            .expect("read")
            .expect("row")
            .status,
        Delivery::Read,
        "a message to ourselves is read once the phone has it"
    );
}

#[test]
fn a_delivery_receipt_from_the_phone_number_moves_only_the_named_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "R").expect("chat");
    for (id, when) in [("B1", 100), ("B2", 200)] {
        worker
            .archive
            .insert_message(&own_message(id, when), None)
            .expect("stored");
    }
    worker.on_receipt(&receipt(PEER, &["B2"], ReceiptType::Delivered));
    let status = |id: &str| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("row")
            .status
    };
    assert_eq!(status("B2"), Delivery::Delivered);
    assert_eq!(status("B1"), Delivery::Sent);
}
