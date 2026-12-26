//! Mentions, and the labels of quoted messages.

use super::*;

/// Builds a synthetic message carrying protocol quote context for parser regression tests.
fn message_quoting(sender: &str, sender_name: Option<&str>) -> Message {
    Message {
        id: "message".into(),
        chat: "15550001111@s.whatsapp.net".into(),
        sender: "15550001111@s.whatsapp.net".into(),
        sender_name: None,
        from_me: true,
        timestamp: 1,
        content: Content::text("reply"),
        status: Delivery::Sent,
        delivered_at: None,
        read_at: None,
        quoted: Some(Quoted {
            labelled: None,
            chat: None,
            id: "quoted".into(),
            sender: sender.into(),
            sender_name: sender_name.map(str::to_owned),
            summary: "quoted message".into(),
            mentions: Vec::new(),
        }),
        reactions: Vec::new(),
        history_order: None,
        edited: false,
        mentions: Vec::new(),
        forwarded: false,
        thumbnail: None,
    }
}

#[test]
fn polish_refreshes_a_stale_quote_label_when_the_sender_id_is_unchanged() {
    const SENDER: &str = "15551234567@s.whatsapp.net";
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    worker.contacts.insert(
        SENDER.into(),
        Contact {
            id: SENDER.into(),
            full_name: Some("Current Contact".into()),
            first_name: None,
            push_name: None,
            saved: false,
        },
    );
    let mut message = message_quoting(SENDER, Some("+1 555 123 456 7"));

    worker.polish(&mut message);

    let quoted = message.quoted.expect("quote");
    assert_eq!(quoted.sender, SENDER);
    assert_eq!(quoted.sender_name.as_deref(), Some("Current Contact"));
}

#[test]
fn polish_preserves_an_archived_quote_label_for_an_unmapped_lid() {
    const SENDER: &str = "424242@lid";
    let (worker, _events, _inbox, _wa) = receipt_tests::worker();
    let mut message = message_quoting(SENDER, Some("~Archived Sender"));

    worker.polish(&mut message);

    let quoted = message.quoted.expect("quote");
    assert_eq!(quoted.sender, SENDER);
    assert_eq!(quoted.sender_name.as_deref(), Some("~Archived Sender"));
}

/// A group reply quoting a photo whose caption mentions a member by
/// privacy id, as WhatsApp sends it in a group that uses them.
fn reply_quoting_a_lid_mention(listed: bool) -> wa::Message {
    use whatsapp_rust::prelude::MessageField;
    let quoted = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("@987654321012345 looks sharp".into());
            proto.context_info = if listed {
                MessageField::some({
                    let mut proto = wa::ContextInfo::default();
                    proto.mentioned_jid = vec!["987654321012345@lid".into()];
                    proto
                })
            } else {
                MessageField::none()
            };
            proto
        });
        proto
    };
    outgoing_text(
        "agreed".into(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("photo".into());
            proto.participant = Some("15550002222@s.whatsapp.net".into());
            proto.quoted_message = MessageField::some(quoted);
            proto
        }),
        &[],
    )
}

#[test]
fn quoted_privacy_id_mentions_follow_the_summary_to_the_phone_number() {
    const LID: &str = "987654321012345";
    const PN: &str = "15550003333";
    for listed in [true, false] {
        let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
        worker.lid_to_pn.insert(LID.into(), PN.into());
        let quoted = worker
            .quoted_of(&reply_quoting_a_lid_mention(listed))
            .expect("quote");
        assert_eq!(quoted.summary, format!("Photo: @{PN} looks sharp"));
        assert_eq!(
            quoted.mentions,
            vec![MentionRef {
                user: PN.into(),
                id: format!("{PN}@s.whatsapp.net"),
            }],
            "listed: {listed}"
        );
        let named = crate::markup::plain(
            &quoted.summary,
            &[crate::markup::Mention {
                user: quoted.mentions[0].user.clone(),
                name: "Mira".into(),
            }],
        );
        assert_eq!(named, "Photo: @Mira looks sharp");
    }
}

#[test]
fn polish_matches_archived_privacy_id_quote_mentions_to_the_summary() {
    const LID: &str = "987654321012345";
    const PN: &str = "15550003333";
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    let mut message = message_quoting("15550002222@s.whatsapp.net", None);
    if let Some(quoted) = message.quoted.as_mut() {
        quoted.summary = format!("Photo: @{LID} looks sharp");
        quoted.mentions = vec![MentionRef {
            user: LID.into(),
            id: format!("{LID}@lid"),
        }];
    }

    // Before the mapping is known the privacy id still matches itself.
    worker.polish(&mut message);
    let quoted = message.quoted.as_ref().expect("quote");
    assert_eq!(quoted.mentions[0].user, LID);
    assert!(quoted.summary.contains(&format!("@{LID}")));

    worker.lid_to_pn.insert(LID.into(), PN.into());
    worker.polish(&mut message);
    let quoted = message.quoted.expect("quote");
    assert_eq!(quoted.summary, format!("Photo: @{PN} looks sharp"));
    assert_eq!(
        quoted.mentions,
        vec![MentionRef {
            user: PN.into(),
            id: format!("{PN}@s.whatsapp.net"),
        }]
    );
}

#[test]
fn outgoing_mentions_share_context_with_a_quote() {
    let mentions = vec!["491702222222@s.whatsapp.net".to_owned()];
    let message = outgoing_text(
        "hello @491702222222".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("quoted".to_owned());
            proto
        }),
        &mentions,
    );

    assert_eq!(message.text_content(), Some("hello @491702222222"));
    let context = context_of(&message).expect("text context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
    assert_eq!(context.mentioned_jid, mentions);
}

#[test]
fn mentioning_everyone_sets_its_bit_and_keeps_other_mentions() {
    let member = "491702222222@s.whatsapp.net".to_owned();
    let mentions = vec![crate::mentions::ALL_ID.to_owned(), member.clone()];
    let message = outgoing_text(
        "hello @all @491702222222".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("quoted".to_owned());
            proto.non_jid_mentions = Some(2);
            proto
        }),
        &mentions,
    );
    let context = context_of(&message).expect("text context");
    assert_eq!(context.non_jid_mentions, Some(3));
    assert_eq!(context.mentioned_jid, vec![member.clone()]);
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));

    let plain = outgoing_text(
        "hello @all".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.non_jid_mentions = Some(2);
            proto
        }),
        &[],
    );
    assert_eq!(
        context_of(&plain).and_then(|context| context.non_jid_mentions),
        Some(2),
        "the word alone does not notify"
    );

    let (worker, _, _, _) = receipt_tests::worker();
    let recorded = worker.mentions_of(&recorded_mention_ids(&message));
    assert_eq!(
        recorded,
        vec![
            MentionRef {
                user: "491702222222".into(),
                id: member,
            },
            crate::mentions::everyone_ref(),
        ]
    );
}

#[test]
fn text_edits_notify_everyone_only_when_adding_the_mention() {
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    let chat = "123@g.us".to_owned();
    let member = "12025550123@s.whatsapp.net".to_owned();
    worker.archive.ensure_chat(&chat, "Group").unwrap();
    worker
        .archive
        .set_group_info(&chat, None, std::slice::from_ref(&member), false)
        .unwrap();
    for previously_mentioned in [false, true] {
        let mut original = receipt_tests::own_message("edit-target", 1);
        original.chat = chat.clone();
        // The visible word alone must not suppress a newly added mention.
        original.content = Content::text("Original @all");
        if previously_mentioned {
            original.mentions.push(crate::mentions::everyone_ref());
        }
        worker.archive.insert_message(&original, None).unwrap();
        let (message, content, mentions) = worker
            .prepare_text_edit(
                &chat,
                &original.id,
                "Edited @all @12025550123".into(),
                vec![member.clone()],
            )
            .unwrap();
        assert_eq!(message.text_content(), Some("Edited @all @12025550123"));
        let context = context_of(&message).unwrap();
        assert_eq!(
            crate::mentions::flagged(context.non_jid_mentions),
            !previously_mentioned,
            "only a newly added everyone mention should notify"
        );
        assert_eq!(context.mentioned_jid, vec![member.clone()]);
        let unsent = worker
            .archive
            .message(&chat, &original.id)
            .unwrap()
            .unwrap();
        assert_eq!(
            unsent.content, original.content,
            "nothing is stored before WhatsApp accepts the edit"
        );
        let generation = worker.begin_edit(&chat, &original.id);
        worker.edit_settled(
            chat.clone(),
            original.id.clone(),
            generation,
            Ok((content, mentions)),
        );
        let stored = worker
            .archive
            .message(&chat, &original.id)
            .unwrap()
            .unwrap();
        assert!(stored.edited);
        assert_eq!(stored.content, Content::text("Edited @all @12025550123"));
        assert_eq!(
            stored.mentions,
            worker.mentions_of(&[member.clone(), crate::mentions::ALL_ID.into()])
        );

        let (removed, content, mentions) = worker
            .prepare_text_edit(&chat, &original.id, "No mentions".into(), vec![])
            .unwrap();
        assert!(recorded_mention_ids(&removed).is_empty());
        let generation = worker.begin_edit(&chat, &original.id);
        worker.edit_settled(
            chat.clone(),
            original.id.clone(),
            generation,
            Ok((content, mentions)),
        );
        let stored = worker
            .archive
            .message(&chat, &original.id)
            .unwrap()
            .unwrap();
        assert!(stored.mentions.is_empty());
    }
}

#[test]
fn mention_everyone_follows_the_group_gate() {
    let (worker, _, _, _) = receipt_tests::worker();
    let chat = "123@g.us";
    worker.archive.ensure_chat(chat, "Group").unwrap();
    assert!(!worker.wants_mention_all(chat, "hi @all"));
    worker
        .archive
        .set_group_info(chat, None, &["1@s.whatsapp.net".into()], false)
        .unwrap();
    assert!(worker.wants_mention_all(chat, "hi @all"));
    assert!(!worker.wants_mention_all(chat, "hi @alligator"));
    let many: Vec<String> = (0..33)
        .map(|index| format!("{index}@s.whatsapp.net"))
        .collect();
    worker
        .archive
        .set_group_info(chat, None, &many, false)
        .unwrap();
    assert!(!worker.wants_mention_all(chat, "hi @all"));
    worker.archive.set_group_rights(chat, true, true).unwrap();
    assert!(worker.wants_mention_all(chat, "hi @all"));
}

#[test]
fn a_reply_does_not_keep_the_quoted_everyone_bit() {
    let quoted = wa::Message::text_with_context("hello @all", {
        let mut proto = wa::ContextInfo::default();
        proto.non_jid_mentions = Some(1);
        proto
    });
    let mut context = {
        let mut proto = wa::ContextInfo::default();
        proto.non_jid_mentions = Some(3);
        proto.quoted_message = MessageField::some(quoted);
        proto
    };
    silence_everyone(&mut context);
    assert_eq!(context.non_jid_mentions, Some(2));
    let quoted = context.quoted_message.as_option().expect("quoted");
    assert_eq!(
        context_of(quoted).and_then(|inner| inner.non_jid_mentions),
        None
    );

    let wrapped = {
        let mut proto = wa::Message::default();
        proto.ephemeral_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some(wa::Message::text_with_context("wrapped @all", {
                let mut proto = wa::ContextInfo::default();
                proto.non_jid_mentions = Some(3);
                proto
            }));
            proto
        });
        proto
    };
    let mut context = {
        let mut proto = wa::ContextInfo::default();
        proto.quoted_message = MessageField::some(wrapped);
        proto
    };
    silence_everyone(&mut context);
    let quoted = context.quoted_message.as_option().unwrap();
    assert_eq!(quoted.text_content(), Some("wrapped @all"));
    assert_eq!(
        context_of(quoted.base_message()).and_then(|inner| inner.non_jid_mentions),
        Some(2)
    );
}
