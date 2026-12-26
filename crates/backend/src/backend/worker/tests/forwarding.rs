//! What a forwarded message keeps.

use super::*;

#[test]
fn forwarding_our_own_message_carries_no_forwarded_mark() {
    let original = wa::Message::text_with_context("good morning", wa::ContextInfo::default());
    let (forward, _) = outgoing_forward(&original, None, true);
    assert!(!forward.is_forwarded());
    assert_eq!(context_of(&forward).unwrap().forwarding_score, None);
    let (forward, _) = outgoing_forward(&original, None, false);
    assert!(forward.is_forwarded());
}

/// An audio or Lottie sticker holds its reply inside a wrapper. Forwarding
/// it must not carry the message it replied to, and whose, to another
/// chat, and it takes the destination's timer.
#[test]
fn forwarding_a_wrapped_sticker_leaves_its_quote_behind() {
    for audio in [false, true] {
        let mut context = wa::ContextInfo::default();
        context.stanza_id = Some("private-id".into());
        context.participant = Some("200@s.whatsapp.net".into());
        context.remote_jid = Some("200@s.whatsapp.net".into());
        context.quoted_message = MessageField::some(wa::Message::text("private words"));
        context.expiration = Some(7_776_000);
        let mut sticker = wa::message::StickerMessage::default();
        sticker.direct_path = Some("/sticker".into());
        sticker.context_info = MessageField::some(context);
        let mut body = wa::Message::default();
        body.sticker_message = MessageField::some(sticker);
        let mut wrapper = wa::message::FutureProofMessage::default();
        wrapper.message = MessageField::some(body);
        let mut original = wa::Message::default();
        if audio {
            original.audio_sticker_message = MessageField::some(wrapper);
        } else {
            original.lottie_sticker_message = MessageField::some(wrapper);
        }

        for timer in [None, Some(86_400)] {
            let (forward, expiration) = outgoing_forward(&original, timer, false);
            assert_eq!(expiration, timer);
            assert_eq!(forward.audio_sticker_message.is_set(), audio);
            assert_eq!(forward.lottie_sticker_message.is_set(), !audio);
            let sticker = sticker_of(&forward).expect("still a sticker");
            assert_eq!(sticker.direct_path.as_deref(), Some("/sticker"));
            let context = sticker.context_info.as_option().expect("context");
            assert!(!context.quoted_message.is_set());
            assert_eq!(context.stanza_id, None);
            assert_eq!(context.participant, None);
            assert_eq!(context.remote_jid, None);
            assert_eq!(context.expiration, timer);
            assert_eq!(context.is_forwarded, Some(true));
        }
        let (own, _) = outgoing_forward(&original, None, true);
        assert!(!forwarded_of(&own));
    }
}

#[test]
fn forwarding_clears_only_the_everyone_bit() {
    let original = wa::Message::text_with_context("hello @all", {
        let mut proto = wa::ContextInfo::default();
        proto.non_jid_mentions = Some(3);
        proto
    });
    let (forward, _) = outgoing_forward(&original, None, false);
    let context = context_of(&forward).expect("forward context");
    assert_eq!(context.non_jid_mentions, Some(2));
    assert_eq!(context.is_forwarded, Some(true));
    assert!(recorded_mention_ids(&forward).is_empty());
}

/// A forward goes without the people its `@` tokens name, so nobody is
/// tagged again, and spells each token out as the name it goes by here,
/// so neither the destination nor our copy shows a bare number or
/// privacy id (#1048). The `@all` notification goes as before.
#[test]
fn forwarding_spells_out_mentions_instead_of_tagging_again() {
    let lid = "100000000001@lid".to_owned();
    let profile = "4915700000002@s.whatsapp.net".to_owned();
    let stranger = "4915700000003@s.whatsapp.net".to_owned();
    let unknown = "100000000009@lid".to_owned();
    let (mut worker, _, _, _) = receipt_tests::worker();
    let me = worker.me();
    let me_user = me.split('@').next().unwrap().to_owned();
    worker.own.name = Some("Carmine".into());
    worker
        .lid_to_pn
        .insert("100000000001".into(), "4915700000001".into());
    let contact = |id: &str, full: Option<&str>, push: Option<&str>| Contact {
        id: id.into(),
        full_name: full.map(Into::into),
        first_name: None,
        push_name: push.map(Into::into),
        saved: false,
    };
    // The contact name wins over the profile name.
    worker.contacts.insert(
        "4915700000001@s.whatsapp.net".into(),
        contact(
            "4915700000001@s.whatsapp.net",
            Some("Ada Lovelace"),
            Some("Ada"),
        ),
    );
    worker
        .contacts
        .insert(profile.clone(), contact(&profile, None, Some("Grace")));

    let text =
        format!("@100000000001 @4915700000002 @4915700000003 @100000000009 @{me_user}, see @all");
    let mut source = wa::ContextInfo::default();
    source.mentioned_jid = vec![
        lid.clone(),
        profile.clone(),
        stranger.clone(),
        unknown.clone(),
        me.clone(),
    ];
    source.non_jid_mentions = Some(1);
    let original = wa::Message::text_with_context(text.clone(), source);

    let names = worker.forward_mention_names(original.base_message());
    let spelled = format!(
        "@Ada Lovelace @Grace @{} @100000000009 @Carmine, see @all",
        crate::util::phone("4915700000003")
    );
    let (mut forward, _) = outgoing_forward(&original, None, false);
    spell_out_body(&mut forward, &names);
    assert_eq!(forward.text_content(), Some(spelled.as_str()));
    let context = context_of(&forward).expect("forward context");
    assert!(context.mentioned_jid.is_empty(), "nobody is tagged again");
    assert_eq!(context.non_jid_mentions, None, "@all does not notify");
    assert!(recorded_mention_ids(&forward).is_empty());

    let mut content = Content::text(&text);
    spell_out_content(&mut content, &names);
    assert_eq!(content, Content::text(&spelled));

    // A caption is spelled out the same way, in the message and our copy.
    let mut picture = wa::Message::default();
    picture.image_message = MessageField::some({
        let mut proto = wa::message::ImageMessage::default();
        proto.caption = Some("look @100000000001".into());
        proto
    });
    spell_out_body(&mut picture, &names);
    assert_eq!(
        picture
            .image_message
            .as_option()
            .unwrap()
            .caption
            .as_deref(),
        Some("look @Ada Lovelace")
    );
}

#[test]
fn forwards_use_only_the_destination_timer() {
    let context = {
        let mut proto = wa::ContextInfo::default();
        proto.expiration = Some(7_776_000);
        proto.ephemeral_setting_timestamp = Some(123);
        proto.ephemeral_shared_secret = Some(vec![1, 2, 3]);
        proto.is_forwarded = Some(true);
        proto.forwarding_score = Some(2);
        proto
    };
    let text = wa::Message::text_with_context("forward me", context.clone());
    let image = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("caption".into());
            proto.direct_path = Some("/media/path".into());
            proto.context_info = MessageField::some(context.clone());
            proto
        });
        proto
    };
    let contacts = {
        let mut proto = wa::Message::default();
        proto.contacts_array_message = MessageField::some({
            let mut proto = wa::message::ContactsArrayMessage::default();
            proto.context_info = MessageField::some(context);
            proto
        });
        proto
    };
    for original in [text, image, contacts] {
        for timer in [None, Some(0), Some(86_400)] {
            let expected = timer.filter(|value| *value > 0);
            let (forward, expiration) = outgoing_forward(&original, timer, false);
            assert_eq!(expiration, expected);
            assert_eq!(forward.get_ephemeral_expiration(), expected);
            let context = context_of(&forward).unwrap();
            assert_eq!(context.expiration, expected);
            assert_eq!(context.ephemeral_setting_timestamp, None);
            assert_eq!(context.ephemeral_shared_secret, None);
            assert_eq!(context.is_forwarded, Some(true));
            assert_eq!(context.forwarding_score, Some(3));
            if let Some(image) = forward.image_message.as_option() {
                assert_eq!(image.caption.as_deref(), Some("caption"));
                assert_eq!(image.direct_path.as_deref(), Some("/media/path"));
            }
            assert_eq!(original.get_ephemeral_expiration(), Some(7_776_000));
        }
    }
}

/// Checks that forwarding retains content while removing source conversation delivery and quote state.
#[test]
fn forwarded_rows_keep_content_but_reset_conversation_state() {
    let source = Message {
        id: "source".into(),
        chat: "one@s.whatsapp.net".into(),
        sender: "one@s.whatsapp.net".into(),
        sender_name: Some("Ada".into()),
        from_me: false,
        timestamp: 10,
        content: Content::text("hello"),
        status: Delivery::Read,
        delivered_at: Some(11),
        read_at: Some(12),
        quoted: Some(Quoted {
            labelled: None,
            chat: None,
            id: "quoted".into(),
            sender: "two@s.whatsapp.net".into(),
            sender_name: Some("Bob".into()),
            summary: "earlier".into(),
            mentions: Vec::new(),
        }),
        reactions: vec![Reaction {
            sender: "two@s.whatsapp.net".into(),
            from_me: false,
            emoji: "👍".into(),
        }],
        history_order: None,
        edited: true,
        mentions: Vec::new(),
        forwarded: false,
        thumbnail: Some(vec![1]),
    };
    let mention = MentionRef {
        user: "3".into(),
        id: "3@s.whatsapp.net".into(),
    };

    let forwarded = forwarded_row(
        source,
        "target@g.us".into(),
        "me@s.whatsapp.net".into(),
        "new".into(),
        20,
        vec![mention.clone()],
        Some(vec![2]),
    );

    assert_eq!(forwarded.id, "new");
    assert_eq!(forwarded.chat, "target@g.us");
    assert_eq!(forwarded.sender, "me@s.whatsapp.net");
    assert!(forwarded.from_me && forwarded.forwarded);
    assert_eq!(forwarded.timestamp, 20);
    assert_eq!(forwarded.status, Delivery::Pending);
    assert!(forwarded.delivered_at.is_none() && forwarded.read_at.is_none());
    assert!(forwarded.quoted.is_none() && forwarded.reactions.is_empty());
    assert!(!forwarded.edited);
    assert_eq!(forwarded.mentions, vec![mention]);
    assert_eq!(forwarded.thumbnail, Some(vec![2]));
    assert_eq!(forwarded.content, Content::text("hello"));
}
