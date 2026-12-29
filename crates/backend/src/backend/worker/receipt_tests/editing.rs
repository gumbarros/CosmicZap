//! Edits, sealed ones included.

use super::*;

#[test]
fn a_read_naming_an_edit_made_on_the_phone_counts_for_the_edited_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let now = crate::util::now();
    worker.archive.ensure_chat(group, "Group").unwrap();
    let (message, info) = sent_elsewhere(group, "original", now - 10);
    worker.ingest(&message, &info);
    worker.save_group_recipients(group, "original", &[PEER.into()]);
    let (_, edit_info) = sent_elsewhere(group, "edit", now - 5);
    let edit = {
        let mut key = wa::MessageKey::default();
        key.id = Some("original".into());
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(wa::Message::text("edited on the phone"));
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    worker.ingest(&Arc::new(edit), &edit_info);
    let mut read = receipt(group, &["edit"], ReceiptType::Read);
    read.source.sender = PEER.parse().unwrap();
    read.source.is_group = true;
    worker.on_receipt(&read);
    let rows = worker.archive.receipts(group, "original").unwrap();
    assert!(
        rows.iter()
            .any(|row| row.id == PEER && row.read_at.is_some())
    );
    assert!(worker.archive.receipts(group, "edit").unwrap().is_empty());
    assert_eq!(
        worker
            .archive
            .message(group, "original")
            .unwrap()
            .unwrap()
            .status,
        Delivery::Read
    );
}

#[tokio::test]
async fn an_edit_sent_from_here_is_kept_for_its_own_session_and_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let sent = |chat: &str, edit: &str, session| Command::EditSent {
        chat: chat.into(),
        id: "m".into(),
        edit: edit.into(),
        session,
    };
    let session = worker.account_session;
    // The chat moved to its phone number while the edit was being sent.
    worker.learn_lid("167650256810092", "4917663430455");
    worker
        .handle_command(sent("167650256810092@lid", "edit", session))
        .await;
    assert_eq!(worker.archive.receipt_target(PEER, "edit").unwrap(), "m");
    worker
        .handle_command(sent(PEER, "departed", session.wrapping_add(1)))
        .await;
    assert_eq!(
        worker.archive.receipt_target(PEER, "departed").unwrap(),
        "departed"
    );
}

#[test]
fn an_edit_from_history_counts_its_reads_without_giving_an_audience() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let now = crate::util::now();
    worker.archive.ensure_chat(group, "Group").unwrap();
    worker
        .archive
        .set_group_info(group, None, &[ME.into(), PEER.into()], false)
        .unwrap();
    // The read arrives before the history that names the edit.
    let mut read = receipt(group, &["edit"], ReceiptType::Read);
    read.source.sender = PEER.parse().unwrap();
    read.source.is_group = true;
    worker.on_receipt(&read);
    let snapshot = {
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        let mut key = wa::MessageKey::default();
        key.id = Some("original".into());
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(wa::Message::text("edited offline"));
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = group.into();
        let mut entry = history_entry(group, "edit", true, None, snapshot, Vec::new(), None);
        entry.message.get_or_insert_default().message_timestamp = Some(now as u64);
        proto.messages = vec![entry];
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
    assert_eq!(
        worker.archive.receipt_target(group, "edit").unwrap(),
        "original"
    );
    let rows = worker.archive.receipts(group, "original").unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].read_at.is_some() && !rows[0].expected);
    assert!(
        !worker
            .archive
            .has_group_audience(group, "original")
            .unwrap()
    );
}

#[test]
fn history_applies_a_read_that_waited_for_an_already_edited_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let now = crate::util::now();
    // The phone's edit arrives, then a read naming it, then the message.
    worker.record_edit_id(PEER, "edit", "original");
    worker.on_receipt(&receipt(PEER, &["edit"], ReceiptType::Read));
    let snapshot = {
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        let mut key = wa::MessageKey::default();
        key.id = Some("original".into());
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(wa::Message::text("edited"));
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        let mut entry = history_entry(PEER, "edit", true, None, snapshot, Vec::new(), None);
        entry.message.get_or_insert_default().message_timestamp = Some((now - 60) as u64);
        proto.messages = vec![entry];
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
    let stored = worker.archive.message(PEER, "original").unwrap().unwrap();
    assert_eq!(stored.status, Delivery::Read);
    assert!(stored.read_at.is_some());
}

/// Editing a file's caption sends the caption alone: the file keeps its
/// name, type, size and page count (#1515), whether the edit arrives live
/// or in history, before or after the original.
#[test]
fn a_caption_edit_keeps_the_attachments_details() {
    let document = |name: Option<&str>, caption: &str| {
        let mut document = wa::message::DocumentMessage::default();
        document.caption = Some(caption.into());
        if let Some(name) = name {
            document.file_name = Some(name.into());
            document.mimetype = Some("application/pdf".into());
            document.file_length = Some(4096);
            document.page_count = Some(3);
        }
        let mut proto = wa::Message::default();
        proto.document_message = MessageField::some(document);
        proto
    };
    let video = |full: bool, caption: &str| {
        let mut video = wa::message::VideoMessage::default();
        video.caption = Some(caption.into());
        if full {
            video.mimetype = Some("video/mp4".into());
            video.file_length = Some(2048);
            video.seconds = Some(7);
            video.width = Some(640);
            video.height = Some(360);
        }
        let mut proto = wa::Message::default();
        proto.video_message = MessageField::some(video);
        proto
    };
    let edit = |target: &str, body: wa::Message| {
        let mut key = wa::MessageKey::default();
        key.id = Some(target.into());
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(body);
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    let entry =
        |id: &str, body: wa::Message| history_entry(PEER, id, false, None, body, Vec::new(), None);
    let check = |worker: &Worker, how: &str| {
        let filed = worker.archive.message(PEER, "file").unwrap().unwrap();
        assert!(filed.edited, "{how}");
        let Content::Document {
            media,
            file_name,
            caption,
            pages,
        } = filed.content
        else {
            panic!("{how}: still a document");
        };
        assert_eq!(caption.as_deref(), Some("Fixed"), "{how}");
        assert_eq!(file_name, "report.pdf", "{how}");
        assert_eq!(media.mime, "application/pdf", "{how}");
        assert_eq!((media.size, pages), (4096, Some(3)), "{how}");
    };

    let (mut worker, _events, _inbox, _wa) = worker();
    file_history_entries_for(
        &mut worker,
        PEER,
        vec![
            entry("file", document(Some("report.pdf"), "Fxied")),
            entry("clip", video(true, "Fxied")),
        ],
    );
    for body in [
        edit("file", document(None, "Fixed")),
        edit("clip", video(false, "Fixed")),
    ] {
        let info = MessageInfo {
            id: "edit-event".into(),
            source: MessageSource {
                chat: PEER.parse().unwrap(),
                sender: PEER.parse().unwrap(),
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(120).unwrap(),
            ..Default::default()
        };
        worker.ingest(&Arc::new(body), &info);
    }
    check(&worker, "live");
    let clip = worker.archive.message(PEER, "clip").unwrap().unwrap();
    let Content::Video {
        media,
        seconds,
        caption,
        ..
    } = clip.content
    else {
        panic!("still a video");
    };
    assert_eq!(caption.as_deref(), Some("Fixed"));
    assert_eq!(
        (media.size, media.width, media.height, seconds),
        (2048, Some(640), Some(360), Some(7))
    );

    for edit_first in [false, true] {
        let (mut worker, _events, _inbox, _wa) = self::worker();
        let mut entries = vec![
            entry("file", document(Some("report.pdf"), "Fxied")),
            entry("edit-event", edit("file", document(None, "Fixed"))),
        ];
        if edit_first {
            entries.reverse();
        }
        for entry in entries {
            file_history_entries_for(&mut worker, PEER, vec![entry]);
        }
        check(&worker, "history");
    }
}

#[test]
fn live_edits_replace_everyone_and_participant_mentions() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let sender = "12025550123@s.whatsapp.net";
    let member = "12025550999@s.whatsapp.net";
    file_history_entries_for(
        &mut worker,
        group,
        vec![history_entry(
            group,
            "target",
            false,
            Some(sender),
            wa::Message::text("Original"),
            vec![],
            None,
        )],
    );
    let ingest_edit = |worker: &mut Worker, body: wa::Message| {
        let edit = Arc::new({
            let mut proto = wa::Message::default();
            proto.protocol_message = MessageField::some({
                let mut proto = wa::message::ProtocolMessage::default();
                proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                proto.key = MessageField::some({
                    let mut proto = wa::MessageKey::default();
                    proto.id = Some("target".into());
                    proto
                });
                proto.edited_message = MessageField::some(body);
                proto
            });
            proto
        });
        let info = MessageInfo {
            id: "edit-event".into(),
            source: MessageSource {
                chat: group.parse().unwrap(),
                sender: sender.parse().unwrap(),
                is_group: true,
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(120).unwrap(),
            ..Default::default()
        };
        worker.ingest(&edit, &info);
    };
    ingest_edit(&mut worker, {
        let mut proto = wa::Message::default();
        proto.ephemeral_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some(wa::Message::text_with_context(
                "Edited @all @12025550999",
                {
                    let mut proto = wa::ContextInfo::default();
                    proto.non_jid_mentions = Some(1);
                    proto.mentioned_jid = vec![member.into()];
                    proto
                },
            ));
            proto
        });
        proto
    });
    let updated = worker.archive.message(group, "target").unwrap().unwrap();
    assert_eq!(updated.content, Content::text("Edited @all @12025550999"));
    assert_eq!(
        updated.mentions,
        vec![
            MentionRef {
                user: "12025550999".into(),
                id: member.into(),
            },
            crate::mentions::everyone_ref(),
        ]
    );
    ingest_edit(&mut worker, wa::Message::text("No mentions now"));
    let updated = worker.archive.message(group, "target").unwrap().unwrap();
    assert_eq!(updated.content, Content::text("No mentions now"));
    assert!(updated.mentions.is_empty());
    assert!(updated.edited);

    let original_image = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("Original caption".into());
            proto.mimetype = Some("image/jpeg".into());
            proto
        });
        proto
    };
    file_history_entries_for(
        &mut worker,
        group,
        vec![history_entry(
            group,
            "image-target",
            false,
            Some(sender),
            original_image,
            vec![],
            None,
        )],
    );
    let path = std::path::Path::new("/synthetic/live-edit.jpg");
    worker
        .archive
        .set_media_path(group, "image-target", path)
        .unwrap();
    let edited_image = Arc::new({
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("image-target".into());
                proto
            });
            proto.edited_message = MessageField::some({
                let mut proto = wa::Message::default();
                proto.image_message = MessageField::some({
                    let mut proto = wa::message::ImageMessage::default();
                    proto.caption = Some("Caption @all".into());
                    proto.mimetype = Some("image/jpeg".into());
                    proto.context_info = MessageField::some({
                        let mut proto = wa::ContextInfo::default();
                        proto.non_jid_mentions = Some(1);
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
    let info = MessageInfo {
        id: "image-edit-event".into(),
        source: MessageSource {
            chat: group.parse().unwrap(),
            sender: sender.parse().unwrap(),
            is_group: true,
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(121).unwrap(),
        ..Default::default()
    };
    worker.ingest(&edited_image, &info);
    let updated = worker
        .archive
        .message(group, "image-target")
        .unwrap()
        .unwrap();
    assert_eq!(updated.mentions, vec![crate::mentions::everyone_ref()]);
    match updated.content {
        Content::Image { caption, media, .. } => {
            assert_eq!(caption.as_deref(), Some("Caption @all"));
            assert_eq!(media.path.as_deref(), Some(path));
        }
        other => panic!("unexpected edited image: {other:?}"),
    }
}

#[test]
fn history_fidelity_rekeys_an_edited_history_snapshot_to_its_original() {
    let raw = {
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("original-id".into());
                proto
            });
            proto.edited_message = MessageField::some(wa::Message::text("Updated fixture"));
            proto
        });
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "separate-edit-id",
            false,
            None,
            raw,
            Vec::new(),
            None,
        )];
        proto
    });
    assert_eq!(parsed.messages.len(), 1);
    assert_eq!(parsed.messages[0].id, "original-id");
    assert_eq!(parsed.messages[0].content, Content::text("Updated fixture"));
    assert!(parsed.messages[0].edited);
    assert_eq!(parsed.messages[0].timestamp, 100);
}

/// An edit WhatsApp sealed with the original's secret, as history carries
/// one made before linking (#582). The author edits, so the author is
/// both the original's sender and the editor.
fn sealed_edit(target: &str, author: &str, secret: &[u8], text: &str) -> wa::Message {
    use whatsapp_rust::wacore::message_edit::{MessageEditContext, encrypt_message_edit};
    let inner = {
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some(target.into());
                proto
            });
            proto.edited_message = MessageField::some(wa::Message::text(text));
            proto
        });
        proto
    };
    let (payload, iv) = encrypt_message_edit(
        &inner,
        &whatsapp_rust::MessageSecret::try_from(secret).unwrap(),
        &MessageEditContext {
            original_msg_id: target,
            original_sender_jid: author,
            editor_jid: author,
        },
    )
    .unwrap();
    let mut proto = wa::Message::default();
    proto.secret_encrypted_message = MessageField::some({
        let mut proto = wa::message::SecretEncryptedMessage::default();
        proto.secret_enc_type =
            Some(wa::message::secret_encrypted_message::SecretEncType::MESSAGE_EDIT);
        proto.target_message_key = MessageField::some({
            let mut proto = wa::MessageKey::default();
            proto.id = Some(target.into());
            proto.remote_jid = Some(author.into());
            proto
        });
        proto.enc_payload = Some(payload);
        proto.enc_iv = Some(iv.to_vec());
        proto
    });
    proto
}

#[test]
fn history_parses_a_sealed_edit_under_its_original() {
    let secret = [7u8; 32];
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &secret, "Edited fixture"),
            Vec::new(),
            None,
        )];
        proto
    });
    assert_eq!(parsed.diagnostics.unclassified, 0);
    assert_eq!(parsed.diagnostics.encrypted_edits, 1);
    assert_eq!(parsed.messages.len(), 1);
    assert_eq!(parsed.messages[0].id, "original-id");
    assert!(parsed.messages[0].edited);
    assert!(parsed.messages[0].sealed_edit.is_some());
    assert!(parsed.messages[0].poll_secret.is_none());
}

#[test]
fn history_files_a_sealed_edit_without_its_original() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let secret = vec![9u8; 32];
    // The phone's entry for the edited message names its secret.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &secret, "Edited fixture"),
            Vec::new(),
            Some(secret.clone()),
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .expect("the edited message is filed under its own id");
    assert_eq!(row.content, Content::text("Edited fixture"));
    assert!(row.edited);
    assert_eq!(row.timestamp, 100);
    assert!(
        worker
            .archive
            .message(PEER, "edit-envelope")
            .unwrap()
            .is_none()
    );
    // Its secret stays with it, so later reactions to it can be opened.
    let raw = worker.archive.raw(PEER, "original-id").unwrap().unwrap();
    assert_eq!(message_secret_from_raw(&raw), Some(secret));
}

#[test]
fn history_applies_a_sealed_edit_with_the_archived_originals_secret() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let secret = vec![5u8; 32];
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "original-id",
            false,
            None,
            wa::Message::text("Before editing"),
            Vec::new(),
            Some(secret.clone()),
        )],
    );
    // A later chunk carries the edit alone, without a secret of its own.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &secret, "Edited fixture"),
            Vec::new(),
            None,
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .unwrap();
    assert_eq!(row.content, Content::text("Edited fixture"));
    assert!(row.edited);
    // A replay of the original does not undo it.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "original-id",
            false,
            None,
            wa::Message::text("Before editing"),
            Vec::new(),
            Some(secret),
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .unwrap();
    assert_eq!(row.content, Content::text("Edited fixture"));
}

#[test]
fn history_leaves_a_sealed_edit_it_cannot_open() {
    let (mut worker, _events, _inbox, _wa) = worker();
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "original-id",
            false,
            None,
            wa::Message::text("Before editing"),
            Vec::new(),
            None,
        )],
    );
    // Sealed with a secret nobody here knows.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &[3u8; 32], "Edited fixture"),
            Vec::new(),
            Some(vec![4u8; 32]),
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .unwrap();
    assert_eq!(row.content, Content::text("Before editing"));
    assert!(!row.edited);
}
