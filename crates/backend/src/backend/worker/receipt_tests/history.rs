//! What a history sync files.

use super::*;

#[test]
fn history_keeps_ephemeral_metadata() {
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.ephemeral_expiration = Some(7_776_000);
        proto.ephemeral_setting_timestamp = Some(1_700_000_000);
        proto
    });

    assert_eq!(parsed.ephemeral_expiration, Some(7_776_000));
    assert_eq!(parsed.ephemeral_setting_timestamp, Some(1_700_000_000));
}

/// A pin for everyone of the message "target".
fn target_pin() -> wa::message::PinInChatMessage {
    let mut pin = wa::message::PinInChatMessage::default();
    pin.key = MessageField::some({
        let mut key = wa::MessageKey::default();
        key.id = Some("target".into());
        key
    });
    pin.r#type = Some(wa::message::pin_in_chat_message::Type::PinForAll);
    pin
}

#[test]
fn pin_action_reads_the_target_and_unpin_type() {
    let pin = target_pin();
    assert_eq!(
        pin_action(&pin, Some(604_800)),
        Some(("target".into(), true, Some(604_800)))
    );
    let mut unpin = pin;
    unpin.r#type = Some(wa::message::pin_in_chat_message::Type::UnpinForAll);
    assert_eq!(
        pin_action(&unpin, Some(0)),
        Some(("target".into(), false, Some(0)))
    );
}

#[test]
fn history_reads_a_pin_without_showing_it_as_a_message() {
    let message = {
        let mut proto = wa::Message::default();
        proto.pin_in_chat_message = MessageField::some(target_pin());
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_add_on_duration_in_secs = Some(604_800);
            proto
        });
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "pin",
            true,
            None,
            message,
            Vec::new(),
            None,
        )];
        proto
    });
    assert!(
        parsed.messages.is_empty(),
        "a pin is not a message of its own"
    );
    assert_eq!(parsed.pins.len(), 1);
    assert_eq!(parsed.pins[0].target, "target");
    assert!(parsed.pins[0].pinned);
    assert_eq!(parsed.pins[0].duration_secs, Some(604_800));
    assert!(
        parsed.pins[0].pinner.by_me,
        "the notice says who pinned it, and this one is ours"
    );
}

#[test]
fn history_restores_a_pin_attached_to_an_older_message() {
    let (mut worker, _, _, _) = worker();
    let now = crate::util::now();
    let mut body = wa::Message::default();
    body.conversation = Some("A pinned message".into());
    let mut entry = history_entry(PEER, "target", false, None, body, vec![], None);
    let mut pin = wa::PinInChat::default();
    pin.r#type = Some(wa::pin_in_chat::Type::PinForAll);
    pin.server_timestamp_ms = Some((now - 120) * 1000);
    let mut context = wa::MessageAddOnContextInfo::default();
    context.message_add_on_duration_in_secs = Some(86_400);
    pin.message_add_on_context_info = MessageField::some(context);
    let mut actor = wa::MessageKey::default();
    actor.id = Some("pin-action".into());
    actor.from_me = Some(true);
    pin.key = MessageField::some(actor);
    entry.message.get_or_insert_default().pin_in_chat = MessageField::some(pin);

    file_history_entries(&mut worker, vec![entry.clone()]);
    let pins = worker.archive.chat_pins(PEER, now).unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].id, "target");
    assert_eq!(pins[0].text, "A pinned message");
    assert_eq!(pins[0].pinned_at, now - 120);
    assert_eq!(pins[0].expires_at, now - 120 + 86_400);
    assert!(pins[0].pinner.by_me);

    worker.archive.unpin(PEER, "target", now).unwrap();
    file_history_entries(&mut worker, vec![entry]);
    assert!(worker.archive.chat_pins(PEER, now).unwrap().is_empty());
}

#[test]
fn history_restores_attached_pins_under_an_edited_messages_original_id() {
    let now = crate::util::now();
    let mut snapshot = wa::Message::default();
    let mut edit = wa::message::ProtocolMessage::default();
    edit.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
    let mut original_key = wa::MessageKey::default();
    original_key.id = Some("target".into());
    edit.key = MessageField::some(original_key);
    edit.edited_message = MessageField::some(wa::Message::text("Edited fixture"));
    snapshot.protocol_message = MessageField::some(edit);

    for add_on_format in [false, true] {
        let (mut worker, _, _, _) = worker();
        let mut entry = history_entry(PEER, "edit-id", true, None, snapshot.clone(), vec![], None);
        let info = entry.message.get_or_insert_default();
        if add_on_format {
            let mut action = wa::Message::default();
            action.pin_in_chat_message = MessageField::some(target_pin());
            let mut add_on = wa::MessageAddOn::default();
            add_on.message_add_on_type = Some(wa::message_add_on::MessageAddOnType::PinInChat);
            add_on.message_add_on = MessageField::some(action);
            add_on.server_timestamp_ms = Some(now * 1000);
            info.message_add_ons.push(add_on);
        } else {
            let mut pin = wa::PinInChat::default();
            pin.r#type = Some(wa::pin_in_chat::Type::PinForAll);
            pin.server_timestamp_ms = Some(now * 1000);
            info.pin_in_chat = MessageField::some(pin);
        }

        file_history_entries(&mut worker, vec![entry]);
        let pins = worker.archive.chat_pins(PEER, now).unwrap();
        assert_eq!(pins.len(), 1, "add-on format: {add_on_format}");
        assert_eq!(pins[0].id, "target");
        assert_eq!(pins[0].text, "Edited fixture");
    }
}

#[test]
fn history_applies_a_pin_add_on_when_the_entry_has_no_body() {
    let (mut worker, _, _, _) = worker();
    let now = crate::util::now();
    let mut body = wa::Message::default();
    body.conversation = Some("Already archived".into());
    let original = history_entry(PEER, "target", true, None, body, vec![], None);
    file_history_entries(&mut worker, vec![original.clone()]);
    worker
        .archive
        .pin(PEER, "target", now - 60, now + 60)
        .unwrap();

    let mut unpin = target_pin();
    unpin.r#type = Some(wa::message::pin_in_chat_message::Type::UnpinForAll);
    let mut action = wa::Message::default();
    action.pin_in_chat_message = MessageField::some(unpin);
    let mut add_on = wa::MessageAddOn::default();
    add_on.message_add_on_type = Some(wa::message_add_on::MessageAddOnType::PinInChat);
    add_on.message_add_on = MessageField::some(action);
    add_on.sender_timestamp_ms = Some(now * 1000);
    let mut entry = original;
    let envelope = entry.message.get_or_insert_default();
    envelope.message = MessageField::none();
    envelope.message_add_ons.push(add_on);
    file_history_entries(&mut worker, vec![entry]);

    assert!(worker.archive.chat_pins(PEER, now).unwrap().is_empty());
    assert!(worker.archive.message(PEER, "target").unwrap().is_some());
}

#[test]
fn history_diagnostics_describe_edit_snapshots_without_personal_data() {
    let edit = {
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("private-parent-id".into());
                proto
            });
            proto.edited_message = MessageField::some(wa::Message::text("Private fixture body"));
            proto
        });
        proto
    };
    let mut absent = history_entry(
        PEER,
        "private-missing-id",
        false,
        None,
        wa::Message::default(),
        Vec::new(),
        None,
    );
    let absent_info = absent.message.as_option_mut().unwrap();
    absent_info.message = MessageField::none();
    absent_info.message_stub_type = Some(wa::web_message_info::StubType::CIPHERTEXT);
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![
            history_entry(PEER, "private-edit-id", false, None, edit, Vec::new(), None),
            history_entry(
                PEER,
                "private-visible-id",
                false,
                None,
                wa::Message::text("Private fixture body"),
                Vec::new(),
                None,
            ),
            absent,
        ];
        proto
    });
    assert_eq!(parsed.diagnostics.entries, 3);
    assert_eq!(parsed.diagnostics.rekeyed_edit_snapshots, 1);
    assert_eq!(parsed.diagnostics.edit_snapshots, 1);
    assert_eq!(parsed.diagnostics.missing_body, 1);
    assert_eq!(parsed.diagnostics.ciphertext_stubs, 1);
    assert_eq!(parsed.messages.len(), 2);
    let report = format!("{:?}", parsed.diagnostics);
    assert!(!report.contains("private-"));
    assert!(!report.contains("Private fixture body"));
    assert!(!report.contains(PEER));
}

#[test]
fn history_fidelity_keeps_the_phones_order_within_one_second() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let entries = [("third", 3), ("first", 1), ("second", 2)]
        .into_iter()
        .map(|(id, order)| {
            let mut entry = history_entry(
                PEER,
                id,
                false,
                None,
                wa::Message::text(id),
                Vec::new(),
                None,
            );
            entry.msg_order_id = Some(order);
            entry
        })
        .collect();
    file_history_entries(&mut worker, entries);
    let messages = worker.archive.messages(PEER, None, 10).unwrap();
    assert_eq!(
        messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"],
    );
}

#[test]
fn history_fidelity_keeps_an_edited_reply_snapshot() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let edited = wa::Message::text_with_context("Updated fixture reply", {
        let mut proto = wa::ContextInfo::default();
        proto.stanza_id = Some("quoted-fixture".into());
        proto.participant = Some(PEER.into());
        proto.quoted_message = MessageField::some(wa::Message::text("Original fixture"));
        proto
    });
    let raw = {
        let mut proto = wa::Message::default();
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(vec![7; 32]);
            proto
        });
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("edited-reply".into());
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto
            });
            proto.edited_message = MessageField::some(edited);
            proto.timestamp_ms = Some(110_000);
            proto
        });
        proto
    };
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edited-reply",
            false,
            None,
            raw,
            Vec::new(),
            None,
        )],
    );
    let message = worker
        .archive
        .message(PEER, "edited-reply")
        .unwrap()
        .expect("an edited history row is a message, not disposable protocol traffic");
    assert_eq!(message.content, Content::text("Updated fixture reply"));
    assert_eq!(message.timestamp, 100, "keep the original send time");
    assert!(message.edited);
    let raw = worker.archive.raw(PEER, "edited-reply").unwrap().unwrap();
    let raw = wa::Message::decode_from_slice(&raw).unwrap();
    assert_eq!(classify(&raw), Some(Content::text("Updated fixture reply")));
    assert_eq!(
        raw.message_context_info.as_option().unwrap().message_secret,
        Some(vec![7; 32])
    );
    assert_eq!(message.quoted.unwrap().id, "quoted-fixture");
}

#[test]
fn history_fidelity_keeps_edit_wrappers_and_view_once_restrictions() {
    let edited = {
        let mut proto = wa::Message::default();
        proto.edited_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some(wa::Message::text("Updated fixture"));
            proto
        });
        proto
    };
    let protected = {
        let mut proto = wa::Message::default();
        proto.view_once_message_v2 = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some({
                let mut proto = wa::Message::default();
                proto.protocol_message = MessageField::some({
                    let mut proto = wa::message::ProtocolMessage::default();
                    proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("protected".into());
                        proto
                    });
                    proto.edited_message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.image_message = MessageField::some({
                            let mut proto = wa::message::ImageMessage::default();
                            proto.caption = Some("Updated fixture caption".into());
                            proto
                        });
                        proto
                    });
                    proto
                });
                proto
            });
            proto
        });
        proto
    };
    let (mut worker, _events, _inbox, _wa) = worker();
    file_history_entries(
        &mut worker,
        vec![
            history_entry(PEER, "wrapped", false, None, edited, Vec::new(), None),
            history_entry(PEER, "protected", false, None, protected, Vec::new(), None),
        ],
    );
    let wrapped = worker.archive.message(PEER, "wrapped").unwrap().unwrap();
    assert!(wrapped.edited);
    assert_eq!(wrapped.content, Content::text("Updated fixture"));
    let protected = worker.archive.message(PEER, "protected").unwrap().unwrap();
    assert!(matches!(
        protected.content,
        Content::PhoneOnly {
            view_once: true,
            ..
        }
    ));
    let raw = worker.archive.raw(PEER, "protected").unwrap().unwrap();
    assert!(wa::Message::decode_from_slice(&raw).unwrap().is_view_once());
}

#[test]
fn history_fidelity_replay_keeps_existing_edits_and_revokes() {
    let (mut worker, _events, _inbox, _wa) = worker();
    for (id, content, edited) in [
        ("edited", Content::text("Updated fixture"), true),
        ("revoked", Content::Revoked, false),
    ] {
        let entry = || {
            history_entry(
                PEER,
                id,
                false,
                None,
                wa::Message::text("Original fixture"),
                Vec::new(),
                None,
            )
        };
        file_history_entries(&mut worker, vec![entry()]);
        worker
            .archive
            .set_content(PEER, id, &content, edited)
            .unwrap();
        let raw = worker.archive.raw(PEER, id).unwrap();
        let mut replay = entry();
        replay.msg_order_id = Some(42);
        file_history_entries(&mut worker, vec![replay]);
        let stored = worker.archive.message(PEER, id).unwrap().unwrap();
        assert_eq!(stored.content, content);
        assert_eq!(stored.edited, edited);
        assert_eq!(stored.history_order, Some(42));
        assert_eq!(worker.archive.raw(PEER, id).unwrap(), raw);
    }
}

// WA Web 2.3000.1045368834, whatspec 1a441f0329c941fcdb238490a6c604550d8a9939:
// WAWebParseHistorySyncProtocolMessageEditProto keeps base metadata, parses
// editedMessage, then replaces id with protocol.key. The outer key identifies
// the latest edit; it need not identify a separate event or an archived row.
#[test]
fn history_fidelity_restores_rekeyed_reply_without_an_original() {
    for original_present in [false, true] {
        let (mut worker, _events, _inbox, _wa) = worker();
        if original_present {
            file_history_entries(
                &mut worker,
                vec![history_entry(
                    PEER,
                    "original-reply",
                    false,
                    None,
                    wa::Message::text("Before editing"),
                    Vec::new(),
                    None,
                )],
            );
        }
        let snapshot = || {
            let body = wa::Message::text_with_context("Updated fixture reply", {
                let mut proto = wa::ContextInfo::default();
                proto.stanza_id = Some("quoted-fixture".into());
                proto.participant = Some(ME.into());
                proto.quoted_message = MessageField::some(wa::Message::text("Earlier fixture"));
                proto
            });
            let mut entry = history_entry(
                PEER,
                "latest-edit-id",
                false,
                None,
                {
                    let mut proto = wa::Message::default();
                    proto.protocol_message = MessageField::some({
                        let mut proto = wa::message::ProtocolMessage::default();
                        proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                        proto.key = MessageField::some({
                            let mut proto = wa::MessageKey::default();
                            proto.id = Some("original-reply".into());
                            // Inner keys may use the sender's perspective.
                            proto.from_me = Some(true);
                            proto
                        });
                        proto.edited_message = MessageField::some(body);
                        proto.timestamp_ms = Some(115_000);
                        proto
                    });
                    proto
                },
                Vec::new(),
                Some(vec![7; 32]),
            );
            entry.msg_order_id = Some(5);
            entry
        };
        // Replaying the same snapshot must also keep a single original row.
        for _ in 0..2 {
            file_history_entries(&mut worker, vec![snapshot()]);
            let messages = worker.archive.messages(PEER, None, 10).unwrap();
            assert_eq!(messages.len(), 1);
            let row = &messages[0];
            assert_eq!(row.id, "original-reply");
            assert_eq!(
                row.timestamp, 100,
                "history envelope supplies the send time"
            );
            assert_eq!(row.history_order, Some(5));
            assert_eq!(row.sender, PEER);
            assert!(!row.from_me);
            assert!(row.edited);
            assert_eq!(row.content, Content::text("Updated fixture reply"));
            assert_eq!(row.quoted.as_ref().unwrap().id, "quoted-fixture");
            let raw = worker.archive.raw(PEER, &row.id).unwrap().unwrap();
            assert_eq!(
                classify(&wa::Message::decode_from_slice(&raw).unwrap()),
                Some(row.content.clone())
            );
            assert_eq!(message_secret_from_raw(&raw), Some(vec![7; 32]));
            assert!(
                worker
                    .archive
                    .message(PEER, "latest-edit-id")
                    .unwrap()
                    .is_none()
            );
        }
        worker
            .archive
            .delete_message(PEER, "original-reply")
            .unwrap();
        file_history_entries(&mut worker, vec![snapshot()]);
        assert!(
            worker.archive.messages(PEER, None, 10).unwrap().is_empty(),
            "a rekeyed snapshot must respect the original message's deletion"
        );
    }
}

#[test]
fn history_fidelity_rejects_edit_snapshots_without_a_target_or_body() {
    for (target, body) in [
        (None, Some(wa::Message::text("Fixture"))),
        (Some(""), Some(wa::Message::text("Fixture"))),
        (Some("original"), None),
    ] {
        let parsed = parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.messages = vec![history_entry(
                PEER,
                "edit-id",
                false,
                None,
                {
                    let mut proto = wa::Message::default();
                    proto.protocol_message = MessageField::some({
                        let mut proto = wa::message::ProtocolMessage::default();
                        proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                        proto.key = MessageField::some({
                            let mut proto = wa::MessageKey::default();
                            proto.id = target.map(str::to_owned);
                            proto
                        });
                        proto.edited_message = body.into();
                        proto
                    });
                    proto
                },
                Vec::new(),
                None,
            )];
            proto
        });
        assert!(parsed.messages.is_empty());
        assert_eq!(parsed.diagnostics.invalid_edits, 1);
    }
}

/// The info panel's listing follows the archive: a picture, a document
/// or a linked text filed, imported, deleted or cleared says so, once per
/// change; a page, a receipt, a reaction, plain text and a duplicate
/// delivery do not.
#[test]
fn listable_archive_changes_are_reported_once_and_others_are_not() {
    use crate::model::{Content, Media, Message};
    let (mut worker, events, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let changes = |events: &std::sync::mpsc::Receiver<Event>| -> Vec<String> {
        events
            .try_iter()
            .filter_map(|event| match event {
                Event::ChatSharedChanged(chat) => Some(chat),
                _ => None,
            })
            .collect()
    };
    let photo = Message {
        content: Content::Image {
            motion: None,
            caption: None,
            media: Media {
                album: None,
                mime: "image/jpeg".into(),
                size: 1,
                width: None,
                height: None,
                path: None,
                state: Default::default(),
            },
        },
        ..own_message("photo", 100)
    };
    worker.store_message(photo.clone(), None, None);
    assert_eq!(
        changes(&events),
        [PEER],
        "the first picture in an empty chat"
    );
    worker.store_message(photo, None, None);
    assert!(
        changes(&events).is_empty(),
        "the same picture delivered again"
    );
    worker.store_message(own_message("plain", 101), None, None);
    assert!(changes(&events).is_empty(), "text without a link");
    worker.send_page(&PEER.to_owned(), None);
    worker.emit_message(PEER, "photo");
    worker.store_plain_reaction(
        PEER,
        PEER,
        false,
        &{
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("photo".into());
                proto
            });
            proto.text = Some("❤️".into());
            proto
        },
        102,
    );
    assert!(changes(&events).is_empty(), "a page, a receipt, a reaction");
    // A document imported from the phone's history.
    let history = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "notes",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.document_message = MessageField::some({
                    let mut proto = wa::message::DocumentMessage::default();
                    proto.mimetype = Some("application/pdf".into());
                    proto.file_name = Some("Notes.pdf".into());
                    proto.file_length = Some(10);
                    proto
                });
                proto
            },
            Vec::new(),
            None,
        )];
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
    assert_eq!(changes(&events), [PEER], "an imported document");
    // A deletion WhatsApp accepted, for this account.
    worker.own.pn = Some("15550001111".into());
    worker.delete_message_here(PEER, "notes");
    assert_eq!(changes(&events), [PEER], "a deleted document");
    worker.delete_message_here(PEER, "plain");
    assert!(changes(&events).is_empty(), "a deleted plain text");
    assert!(worker.empty_chat(PEER, i64::MAX, false, false));
    assert_eq!(changes(&events), [PEER], "a cleared chat");
}
/// WhatsApp's "Always" is a duration of zero, said out loud. A pin that
/// says nothing about its length still ends after seven days.
#[test]
fn a_pin_made_to_last_always_does_not_end_after_a_week() {
    let now = crate::util::now();
    let made = now - 30 * 86_400;
    let context = |duration| {
        let mut context = wa::MessageContextInfo::default();
        context.message_add_on_duration_in_secs = duration;
        MessageField::some(context)
    };
    let pinned = |worker: &Worker| worker.archive.chat_pins(PEER, now).unwrap().len();
    for (duration, expected) in [(Some(0), 1), (None, 0), (Some(86_400), 0)] {
        let mut body = wa::Message::default();
        body.conversation = Some("A pinned message".into());
        let target = history_entry(PEER, "target", false, None, body, vec![], None);
        let mut action = wa::Message::default();
        action.pin_in_chat_message = MessageField::some(target_pin());
        action.message_context_info = context(duration);

        // Pinned while CosmicZap was connected.
        let (mut worker, _, _, _) = worker();
        file_history_entries(&mut worker, vec![target.clone()]);
        worker.ingest_pin(PEER, &target_pin(), &action, made, PEER, false);
        assert_eq!(pinned(&worker), expected, "live, {duration:?}");

        // From the phone's history, as a message of its own.
        let (mut worker, _, _, _) = self::worker();
        let mut entry = history_entry(PEER, "pin", false, None, action.clone(), vec![], None);
        entry.message.get_or_insert_default().message_timestamp = Some(made as u64);
        file_history_entries(&mut worker, vec![target.clone(), entry]);
        assert_eq!(pinned(&worker), expected, "history, {duration:?}");

        // From the phone's history, attached to the message it pins.
        let mut attached = target.clone();
        let info = attached.message.get_or_insert_default();
        info.pin_in_chat = MessageField::some({
            let mut pin = wa::PinInChat::default();
            pin.r#type = Some(wa::pin_in_chat::Type::PinForAll);
            pin.server_timestamp_ms = Some(made * 1000);
            let mut context = wa::MessageAddOnContextInfo::default();
            context.message_add_on_duration_in_secs = duration;
            pin.message_add_on_context_info = MessageField::some(context);
            pin
        });
        let mut add_on_entry = target;
        let info = add_on_entry.message.get_or_insert_default();
        info.message_add_ons.push({
            let mut add_on = wa::MessageAddOn::default();
            add_on.message_add_on_type = Some(wa::message_add_on::MessageAddOnType::PinInChat);
            add_on.message_add_on = MessageField::some(action);
            add_on.server_timestamp_ms = Some(made * 1000);
            add_on
        });
        for (format, entry) in [("attached", attached), ("add-on", add_on_entry)] {
            let (mut worker, _, _, _) = self::worker();
            file_history_entries(&mut worker, vec![entry]);
            assert_eq!(pinned(&worker), expected, "{format}, {duration:?}");
        }
    }
}
