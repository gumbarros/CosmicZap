//! Reactions, live and from history.

use super::*;

#[test]
fn reaction_emoji_prefers_text_then_grouping_key() {
    assert_eq!(
        reaction_emoji(Some("🏆"), Some("👍")).as_deref(),
        Some("🏆")
    );
    assert_eq!(reaction_emoji(Some(""), Some("🏆")).as_deref(), Some("🏆"));
    assert_eq!(reaction_emoji(None, Some("🏆")).as_deref(), Some("🏆"));
    assert_eq!(reaction_emoji(Some("  "), None), None);
}

#[test]
fn history_applies_a_standalone_custom_reaction_from_another_sender() {
    let group = "123-456@g.us";
    let reactor = "12025550999@s.whatsapp.net";
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = group.into();
        proto.messages = vec![
            history_entry(
                group,
                "photo",
                false,
                Some(PEER),
                {
                    let mut proto = wa::Message::default();
                    proto.conversation = Some("caption".into());
                    proto
                },
                Vec::new(),
                None,
            ),
            history_entry(
                group,
                "react",
                false,
                Some(reactor),
                {
                    let mut proto = wa::Message::default();
                    proto.reaction_message = MessageField::some({
                        let mut proto = wa::message::ReactionMessage::default();
                        proto.key = MessageField::some({
                            let mut proto = wa::MessageKey::default();
                            proto.remote_jid = Some(group.into());
                            proto.from_me = Some(false);
                            proto.id = Some("photo".into());
                            proto.participant = Some(PEER.into());
                            proto
                        });
                        proto.text = Some("🏆".into());
                        proto
                    });
                    proto
                },
                Vec::new(),
                None,
            ),
        ];
        proto
    });
    assert!(parsed.messages.iter().all(|message| message.id != "react"));
    assert_eq!(parsed.reactions.len(), 1);
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.apply_history(
        ParsedHistory {
            chats: vec![parsed],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    let stored = worker
        .archive
        .message(group, "photo")
        .unwrap()
        .expect("parent");
    assert_eq!(stored.reactions.len(), 1);
    assert_eq!(stored.reactions[0].emoji, "🏆");
    assert!(!stored.reactions[0].from_me);
    assert_eq!(stored.reactions[0].sender, reactor);
}

#[test]
fn history_reads_aggregated_reactions_from_grouping_key() {
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "photo",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.conversation = Some("caption".into());
                proto
            },
            vec![{
                let mut proto = wa::Reaction::default();
                proto.key = MessageField::some({
                    let mut proto = wa::MessageKey::default();
                    proto.from_me = Some(false);
                    proto.participant = Some(PEER.into());
                    proto
                });
                proto.grouping_key = Some("🏆".into());
                proto
            }],
            None,
        )];
        proto
    });
    assert_eq!(parsed.messages[0].reactions.len(), 1);
    assert_eq!(parsed.messages[0].reactions[0].2, "🏆");
    assert!(!parsed.messages[0].reactions[0].1);
}

#[test]
fn live_grouping_key_reaction_from_another_sender_is_stored() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Ada").unwrap();
    worker
        .archive
        .insert_message(&incoming("photo", 10), None)
        .unwrap();
    let raw = {
        let mut proto = wa::Message::default();
        proto.reaction_message = MessageField::some({
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some("photo".into());
                proto
            });
            proto.grouping_key = Some("🏆".into());
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: PEER.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(20).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    let stored = worker
        .archive
        .message(PEER, "photo")
        .unwrap()
        .expect("parent");
    assert_eq!(stored.reactions.len(), 1);
    assert_eq!(stored.reactions[0].emoji, "🏆");
    assert!(!stored.reactions[0].from_me);
    assert_eq!(stored.reactions[0].sender, PEER);
}

#[test]
fn a_reaction_to_our_message_raises_the_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Ada").unwrap();
    worker
        .archive
        .insert_message(&own_message("ours", 10), None)
        .unwrap();
    worker
        .archive
        .insert_message(&incoming("theirs", 11), None)
        .unwrap();
    let activity = |worker: &Worker| worker.archive.chat(PEER).unwrap().unwrap().last_activity;
    let before = activity(&worker);
    let react = |worker: &mut Worker, target: &str, emoji: &str, at: i64| {
        let reaction = {
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.id = Some(target.into());
                proto
            });
            proto.text = Some(emoji.into());
            proto.sender_timestamp_ms = Some(at * 1000);
            proto
        };
        worker.store_plain_reaction(PEER, PEER, false, &reaction, at * 1000);
    };

    react(&mut worker, "theirs", "👍", 500);
    assert_eq!(activity(&worker), before, "only reactions to our messages");
    react(&mut worker, "ours", "", 600);
    assert_eq!(activity(&worker), before, "a removal raises nothing");
    react(&mut worker, "ours", "❤️", 700);
    assert_eq!(activity(&worker), 700);
    assert_eq!(
        worker
            .archive
            .message(PEER, "ours")
            .unwrap()
            .unwrap()
            .reactions[0]
            .emoji,
        "❤️"
    );
}

#[test]
fn live_encrypted_custom_reaction_from_another_sender_is_stored() {
    let secret = [0x42u8; 32];
    let reactor = "12025550999@s.whatsapp.net";
    let (payload, iv) = whatsapp_rust::wacore::reaction::encrypt_reaction_with_secret(
        "🏆",
        1_700_000_000_123,
        &secret.into(),
        "photo",
        PEER,
        reactor,
    )
    .expect("encrypt");
    let parent_raw = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("caption".into());
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(secret.to_vec());
            proto
        });
        proto
    };
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Ada").unwrap();
    worker
        .archive
        .insert_message(&incoming("photo", 10), Some(&parent_raw.encode_to_vec()))
        .unwrap();
    let raw = {
        let mut proto = wa::Message::default();
        proto.enc_reaction_message = MessageField::some({
            let mut proto = wa::message::EncReactionMessage::default();
            proto.target_message_key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some("photo".into());
                proto.participant = Some(PEER.into());
                proto
            });
            proto.enc_payload = Some(payload);
            proto.enc_iv = Some(iv.to_vec());
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: reactor.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(20).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    let stored = worker
        .archive
        .message(PEER, "photo")
        .unwrap()
        .expect("parent");
    assert_eq!(stored.reactions.len(), 1);
    assert_eq!(stored.reactions[0].emoji, "🏆");
    assert_eq!(stored.reactions[0].sender, reactor);
    assert!(!stored.reactions[0].from_me);
}

#[test]
fn reactions_wait_for_their_message_and_the_newest_wins() {
    let (mut worker, events, _inbox, _wa) = worker();
    let other = "12025550999@s.whatsapp.net";
    react_to(&mut worker, "photo", PEER, "👍", 2_000);
    react_to(&mut worker, "photo", PEER, "", 3_000);
    react_to(&mut worker, "photo", PEER, "❤️", 1_000);
    react_to(&mut worker, "photo", ME, "😂", 2_000);
    react_to(&mut worker, "photo", other, "🔥", 2_000);
    react_to(&mut worker, "photo", other, "🎉", 4_000);
    while events.try_recv().is_ok() {}
    worker.store_message(incoming("photo", 1), None, None);
    let mut got = reactions(&worker, "photo");
    got.sort();
    let mut want = vec![
        (ME.to_owned(), "😂".to_owned()),
        (other.into(), "🎉".into()),
    ];
    want.sort();
    assert_eq!(got, want, "the removal was newer than both of the peer's");
    let shown = events.try_iter().any(|event| {
        matches!(event, Event::Messages { messages, .. }
                if messages.iter().any(|message| message.reactions.len() == 2))
    });
    assert!(shown, "the filed message carries its reactions");
    // After the message, a reaction applies at once, and so does removal.
    react_to(&mut worker, "photo", PEER, "🙏", 5_000);
    react_to(&mut worker, "photo", ME, "", 5_000);
    let mut got = reactions(&worker, "photo");
    got.sort();
    let mut want = vec![
        (PEER.to_owned(), "🙏".to_owned()),
        (other.into(), "🎉".into()),
    ];
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn an_early_reaction_under_a_privacy_id_reaches_the_phone_number_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let raw = {
        let mut proto = wa::Message::default();
        proto.reaction_message = MessageField::some({
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER_LID.into());
                proto.from_me = Some(false);
                proto.id = Some("m".into());
                proto
            });
            proto.text = Some("👍".into());
            proto.sender_timestamp_ms = Some(1_000);
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER_LID.parse().unwrap(),
            sender: PEER_LID.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(1).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    worker.learn_lid("167650256810092", "4917663430455");
    worker.store_message(incoming("m", 1), None, None);
    assert_eq!(reactions(&worker, "m"), [(PEER.into(), "👍".into())]);
}

#[test]
fn an_encrypted_reaction_waits_for_the_secret_of_its_message() {
    let secret = [0x42u8; 32];
    let reactor = "12025550999@s.whatsapp.net";
    let (payload, iv) = whatsapp_rust::wacore::reaction::encrypt_reaction_with_secret(
        "🏆",
        1_700_000_000_123,
        &secret.into(),
        "photo",
        PEER,
        reactor,
    )
    .expect("encrypt");
    let (mut worker, _events, _inbox, _wa) = worker();
    let raw = {
        let mut proto = wa::Message::default();
        proto.enc_reaction_message = MessageField::some({
            let mut proto = wa::message::EncReactionMessage::default();
            proto.target_message_key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some("photo".into());
                proto.participant = Some(PEER.into());
                proto
            });
            proto.enc_payload = Some(payload);
            proto.enc_iv = Some(iv.to_vec());
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: reactor.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(20).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    let parent = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("caption".into());
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(secret.to_vec());
            proto
        });
        proto
    };
    worker.store_message(incoming("photo", 10), Some(parent.encode_to_vec()), None);
    assert_eq!(reactions(&worker, "photo"), [(reactor.into(), "🏆".into())]);
}
