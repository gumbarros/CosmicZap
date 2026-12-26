//! Replies and the quotes they carry.

use super::*;

#[test]
fn replies_keep_the_original_reference_on_the_wire_and_in_the_archive() {
    for chat in [PEER, "123-456@g.us"] {
        for sender in [ME, PEER, "987654321@lid"] {
            let (worker, _, _, _) = worker();
            worker.archive.ensure_chat(chat, "Fixture").unwrap();
            let source = Message {
                chat: chat.into(),
                sender: sender.into(),
                from_me: sender == ME,
                content: Content::text("Original fixture"),
                ..own_message("original", 100)
            };
            let original = wa::Message::text("Original fixture");
            worker
                .archive
                .insert_message(&source, Some(&original.encode_to_vec()))
                .unwrap();
            let (context, shown) = worker.quote(chat, Some("original")).unwrap().unwrap();
            let mut reply = outgoing_text("Reply fixture".into(), Some(context), &[]);
            apply_ephemeral_expiration(&mut reply, Some(86400));
            let raw = reply.encode_to_vec();
            let decoded = wa::Message::decode_from_slice(&raw).unwrap();
            let context = context_of(&decoded).unwrap();
            assert_eq!(context.stanza_id.as_deref(), Some("original"));
            assert_eq!(context.participant.as_deref(), Some(sender));
            assert_eq!(context.remote_jid, None);
            assert_eq!(
                context.quoted_message.as_option().unwrap().text_content(),
                Some("Original fixture")
            );
            assert_eq!(decoded.text_content(), Some("Reply fixture"));
            assert_eq!(worker.quoted_of(&decoded).unwrap().id, "original");
            let row = Message {
                chat: chat.into(),
                quoted: Some(shown),
                content: Content::text("Reply fixture"),
                ..own_message("reply", 101)
            };
            worker.archive.insert_message(&row, Some(&raw)).unwrap();
            let stored = worker.archive.message(chat, "reply").unwrap().unwrap();
            assert_eq!(stored.quoted.unwrap().id, "original");
            let restored = wa::Message::decode_from_slice(
                &worker.archive.raw(chat, "reply").unwrap().unwrap(),
            )
            .unwrap();
            assert_eq!(
                context_of(&restored).unwrap().stanza_id.as_deref(),
                Some("original")
            );
        }
    }
}

#[test]
fn explicit_replies_require_a_valid_original() {
    let (worker, _, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let unavailable = Err(Refusal::QuoteUnavailable);
    assert!(worker.quote(PEER, None).unwrap().is_none());
    assert_eq!(worker.quote(PEER, Some("")).map(|_| ()), unavailable);
    assert_eq!(worker.quote(PEER, Some("missing")).map(|_| ()), unavailable);
    // A row without its raw protobuf cannot be quoted, unless it is a
    // view-once message (`a_view_once_message_is_quoted_from_its_row`).
    let mut row = own_message("original", 100);
    worker.archive.insert_message(&row, None).unwrap();
    assert_eq!(
        worker.quote(PEER, Some("original")).map(|_| ()),
        unavailable
    );
    // Nor can an unreadable protobuf.
    worker.archive.insert_message(&row, Some(&[0xff])).unwrap();
    assert_eq!(
        worker.quote(PEER, Some("original")).map(|_| ()),
        unavailable
    );
    // A readable original is quoted.
    let original = wa::Message::text("old").encode_to_vec();
    worker
        .archive
        .insert_message(&row, Some(&original))
        .unwrap();
    assert!(worker.quote(PEER, Some("original")).unwrap().is_some());
    // A deleted original is not.
    row.content = Content::Revoked;
    worker
        .archive
        .insert_message(&row, Some(&original))
        .unwrap();
    assert_eq!(
        worker.quote(PEER, Some("original")).map(|_| ()),
        unavailable
    );
}

/// Every command that can send a reply, quoting `quoting` in `PEER`.
#[test]
fn private_reply_quotes_the_group_even_with_a_matching_dm_message_id() {
    let (worker, _, _, _) = worker();
    let group = "12345@g.us";
    worker.archive.ensure_chat(group, "Group fixture").unwrap();
    worker.archive.ensure_chat(PEER, "Sender fixture").unwrap();
    let mut original = own_message("original", 100);
    original.chat = group.into();
    original.sender = PEER.into();
    original.from_me = false;
    original.content = Content::text("Group original");
    worker
        .archive
        .insert_message(
            &original,
            Some(&wa::Message::text("Group original").encode_to_vec()),
        )
        .unwrap();
    worker
        .archive
        .insert_message(
            &own_message("original", 100),
            Some(&wa::Message::text("Unrelated DM").encode_to_vec()),
        )
        .unwrap();
    let target = crate::model::ReplyTarget {
        id: "original".into(),
        chat: Some(group.into()),
    };
    let (context, shown) = worker.quote_target(PEER, Some(&target)).unwrap().unwrap();
    assert_eq!(context.remote_jid.as_deref(), Some(group));
    assert_eq!(context.participant.as_deref(), Some(PEER));
    assert_eq!(context.stanza_id.as_deref(), Some("original"));
    assert_eq!(
        context.quoted_message.as_option().unwrap().text_content(),
        Some("Group original")
    );
    assert_eq!(shown.chat.as_deref(), Some(group));
    let mut reply = wa::Message::text("Private reply");
    attach_quote(&mut reply, Some((context, shown.clone()))).unwrap();
    assert_eq!(
        worker.quoted_of(&reply).unwrap().chat.as_deref(),
        Some(group)
    );
    let mut sent = own_message("private-reply", 101);
    sent.quoted = Some(shown.clone());
    worker
        .archive
        .insert_message(&sent, Some(&reply.encode_to_vec()))
        .unwrap();
    assert_eq!(
        worker
            .archive
            .message(PEER, "private-reply")
            .unwrap()
            .unwrap()
            .quoted,
        Some(shown)
    );
    assert_eq!(
        worker
            .quote_target("someone-else@s.whatsapp.net", Some(&target))
            .map(|_| ()),
        Err(Refusal::QuoteUnavailable)
    );
    original.content = Content::Revoked;
    worker.archive.insert_message(&original, None).unwrap();
    assert_eq!(
        worker.quote_target(PEER, Some(&target)).map(|_| ()),
        Err(Refusal::QuoteUnavailable)
    );
}

/// Checks that each send command returns the original group source with its refused private reply.
#[tokio::test]
async fn every_send_path_preserves_the_private_reply_source_when_refused() {
    let (mut worker, events, _commands, _wa) = worker();
    let group = "12345@g.us";
    worker.archive.ensure_chat(group, "Group fixture").unwrap();
    let mut original = own_message("original", 100);
    original.chat = group.into();
    original.sender = PEER.into();
    original.from_me = false;
    worker
        .archive
        .insert_message(
            &original,
            Some(&wa::Message::text("Original").encode_to_vec()),
        )
        .unwrap();
    for (id, reason) in [
        ("original", Refusal::Offline),
        ("missing", Refusal::QuoteUnavailable),
    ] {
        let target = crate::model::ReplyTarget {
            id: id.into(),
            chat: Some(group.into()),
        };
        for (command, unsent) in reply_sends(Some(target.clone())) {
            worker.handle_command(command).await;
            let refused: Vec<_> = events
                .try_iter()
                .filter(|event| matches!(event, Event::SendRefused { .. }))
                .collect();
            assert!(
                matches!(refused.as_slice(), [Event::SendRefused { chat, quoting: Some(quote), unsent: returned, reason: refusal }] if chat == PEER && quote == &target && returned == &unsent && refusal == &reason)
            );
        }
    }
}

#[tokio::test]
async fn view_once_file_refusals_preserve_the_choice_without_falling_back_to_normal_media() {
    let (mut worker, events, _commands, _wa) = worker();
    for (paths, documents, reason) in [
        (vec![PathBuf::from("photo.png")], false, Refusal::Offline),
        (
            vec![PathBuf::from("photo.png")],
            true,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("photo.png"), PathBuf::from("second.jpg")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("clip.mp4")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("photo.bmp")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("photo.tiff")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (Vec::new(), false, Refusal::UnsupportedViewOnce),
    ] {
        let caption = Some("Caption fixture".to_owned());
        worker
            .handle_command(Command::SendFiles {
                chat: PEER.into(),
                paths: paths.clone(),
                documents,
                view_once: true,
                caption: caption.clone(),
                mentions: vec![],
                quoting: None,
            })
            .await;
        let refused: Vec<_> = events
            .try_iter()
            .filter(|event| matches!(event, Event::SendRefused { .. }))
            .collect();
        let expected = Unsent::Files {
            paths,
            documents,
            view_once: true,
            caption,
        };
        assert!(matches!(refused.as_slice(),
                [Event::SendRefused { unsent, reason: actual, .. }]
                    if unsent == &expected && actual == &reason));
    }
    worker
        .handle_command(Command::SendImage {
            chat: PEER.into(),
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            view_once: true,
            caption: Some("Pasted fixture".into()),
            mentions: vec![],
            quoting: None,
        })
        .await;
    assert!(events.try_iter().any(|event| matches!(event,
            Event::SendRefused { unsent: Unsent::Image { view_once: true, caption: Some(caption), .. }, reason: Refusal::Offline, .. }
                if caption == "Pasted fixture")));
}

/// View-once messages are archived without their raw protobuf (#563).
#[test]
fn a_view_once_message_is_quoted_from_its_row() {
    use crate::model::OnceMedia;
    let (worker, _, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    for (id, once, summary) in [
        ("photo", Some(OnceMedia::Photo), "View once photo"),
        ("video", Some(OnceMedia::Video), "View once video"),
        ("voice", Some(OnceMedia::Voice), "View once voice message"),
        ("bare", None, "View once message"),
    ] {
        let mut row = own_message(id, 100);
        row.content = Content::PhoneOnly {
            view_once: true,
            live_location: false,
            once,
        };
        worker.archive.insert_message(&row, None).unwrap();
        let (context, shown) = worker.quote(PEER, Some(id)).unwrap().unwrap();
        assert_eq!(context.stanza_id.as_deref(), Some(id));
        assert_eq!(shown.id, id);
        assert_eq!(shown.summary, summary);
        let quoted = context.quoted_message.as_option().expect("a quoted body");
        assert!(quoted.is_view_once(), "{id}");
        let inner = quoted
            .view_once_message_v2
            .as_option()
            .and_then(|wrapper| wrapper.message.as_option())
            .expect("the wrapped kind");
        assert_eq!(
            inner.video_message.is_set(),
            once == Some(OnceMedia::Video),
            "{id}"
        );
        assert_eq!(
            inner.audio_message.is_set(),
            once == Some(OnceMedia::Voice),
            "{id}"
        );
    }
    // Another placeholder without a protobuf stays refused.
    let mut row = own_message("phone-only", 100);
    row.content = Content::PhoneOnly {
        view_once: false,
        live_location: false,
        once: None,
    };
    worker.archive.insert_message(&row, None).unwrap();
    assert_eq!(
        worker.quote(PEER, Some("phone-only")).map(|_| ()),
        Err(Refusal::QuoteUnavailable)
    );
}

/// Checks that every send path refuses missing originals instead of sending an unquoted reply.
#[tokio::test]
async fn every_send_path_refuses_a_reply_it_cannot_quote() {
    let (mut worker, events, _commands, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    // Stored without its raw protobuf, so it cannot be quoted.
    worker
        .archive
        .insert_message(&own_message("bare", 100), None)
        .unwrap();
    let original = wa::Message::text("hi").encode_to_vec();
    worker
        .archive
        .insert_message(&own_message("original", 101), Some(&original))
        .unwrap();
    let before = worker.archive.messages(PEER, None, 100).unwrap().len();
    for (quoting, reason) in [
        (Some("missing"), Refusal::QuoteUnavailable),
        (Some("bare"), Refusal::QuoteUnavailable),
        // A quotable reply gets past the check and then meets the missing
        // connection: the worker has no client.
        (Some("original"), Refusal::Offline),
        (None, Refusal::Offline),
    ] {
        for (command, unsent) in reply_sends(quoting.map(crate::model::ReplyTarget::from)) {
            let label = format!("{command:?}");
            worker.handle_command(command).await;
            let refused: Vec<_> = events
                .try_iter()
                .filter(|event| matches!(event, Event::SendRefused { .. }))
                .collect();
            assert!(
                matches!(
                    refused.as_slice(),
                    [Event::SendRefused { chat, quoting: q, unsent: u, reason: r }]
                        if chat == PEER && q.as_deref() == quoting && *u == unsent && *r == reason
                ),
                "{label} with {quoting:?}: {refused:?}"
            );
        }
    }
    // Nothing reached the archive, so nothing went out unquoted.
    assert_eq!(
        worker.archive.messages(PEER, None, 100).unwrap().len(),
        before
    );
}

#[tokio::test]
async fn every_send_path_refuses_while_the_client_is_not_connected() {
    let (mut worker, events, _commands, _wa) = worker();
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        directory.path().join("session.db").to_str().unwrap(),
    )
    .await
    .unwrap();
    // Build only, never run: the handle exists, as it does between a
    // dropped connection and the reconnect, but nothing is connected.
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    worker.client = Some(bot.client());
    assert!(!worker.client.as_ref().unwrap().is_socket_connected());
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let original = wa::Message::text("hi").encode_to_vec();
    worker
        .archive
        .insert_message(&own_message("original", 100), Some(&original))
        .unwrap();
    let before = worker.archive.messages(PEER, None, 100).unwrap().len();
    for quoting in [None, Some("original")] {
        for (command, unsent) in reply_sends(quoting.map(Into::into)) {
            let label = format!("{command:?}");
            worker.handle_command(command).await;
            let refused: Vec<_> = events
                .try_iter()
                .filter(|event| matches!(event, Event::SendRefused { .. }))
                .collect();
            assert!(
                matches!(
                    refused.as_slice(),
                    [Event::SendRefused { chat, quoting: q, unsent: u, reason: Refusal::Offline }]
                        if chat == PEER && q.as_deref() == quoting && *u == unsent
                ),
                "{label} with {quoting:?}: {refused:?}"
            );
        }
    }
    worker
        .handle_command(Command::Forward {
            from_chat: PEER.into(),
            messages: vec!["original".into()],
            to_chats: vec![PEER.into()],
        })
        .await;
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );
    // Nothing was filed, so no bubble turned into a failed send.
    assert_eq!(
        worker.archive.messages(PEER, None, 100).unwrap().len(),
        before
    );
}

#[test]
fn attachments_carry_the_quote_alongside_their_mentions() {
    let (worker, _, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let original = wa::Message::text("Original fixture").encode_to_vec();
    worker
        .archive
        .insert_message(&own_message("original", 100), Some(&original))
        .unwrap();
    let attachments = [
        {
            let mut proto = wa::Message::default();
            proto.image_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.video_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.document_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.audio_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.sticker_message = MessageField::some(Default::default());
            proto
        },
    ];
    for mut message in attachments {
        let quote = worker.quote(PEER, Some("original")).unwrap();
        let shown = attach_quote(&mut message, quote).unwrap().unwrap();
        assert_eq!(shown.id, "original");
        add_mentions(&mut message, &[PEER.to_owned()]);
        let decoded = wa::Message::decode_from_slice(&message.encode_to_vec()).unwrap();
        let context = context_of(&decoded).unwrap();
        assert_eq!(
            context.stanza_id.as_deref(),
            Some("original"),
            "{decoded:?}"
        );
        assert_eq!(context.mentioned_jid, vec![PEER.to_owned()]);
        assert_eq!(worker.quoted_of(&decoded).unwrap().id, "original");
    }
    // Without a reply, mentions alone still attach, and nothing is quoted.
    let mut plain = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some(Default::default());
        proto
    };
    assert!(attach_quote(&mut plain, None).unwrap().is_none());
    add_mentions(&mut plain, &[PEER.to_owned()]);
    let context = context_of(&plain).unwrap();
    assert_eq!(context.stanza_id, None);
    assert_eq!(context.mentioned_jid, vec![PEER.to_owned()]);
}
