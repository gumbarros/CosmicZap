//! Building and sending messages.

use super::*;

#[test]
fn an_admin_revoke_names_a_member_by_privacy_id_in_a_lid_group() {
    use super::super::{AddressingMode, Jid, keyed_participant};
    let number: Jid = "5511900000000@s.whatsapp.net".parse().unwrap();
    let lid: Jid = "123456789@lid".parse().unwrap();
    assert_eq!(
        keyed_participant(number.clone(), AddressingMode::Lid, Some("123456789")),
        Some(lid.clone())
    );
    assert_eq!(
        keyed_participant(number.clone(), AddressingMode::Pn, Some("123456789")),
        Some(number.clone()),
        "a group addressed by numbers keyed it by number"
    );
    assert_eq!(
        keyed_participant(number, AddressingMode::Lid, None),
        None,
        "a revoke naming the number would delete nothing"
    );
    assert_eq!(
        keyed_participant(lid.clone(), AddressingMode::Lid, Some("987")),
        Some(lid)
    );
}

#[test]
fn a_receipt_the_account_hides_reaches_only_our_own_devices() {
    let person: Jid = "15550002222@s.whatsapp.net".parse().unwrap();
    let list: Jid = "1700000000@broadcast".parse().unwrap();
    for to in [&person, &list, &Jid::status_broadcast()] {
        // Receipts on in the account: the sender is told, if wanted.
        assert!(receipt_goes(to, true, true, false), "{to}");
        assert!(!receipt_goes(to, false, true, false), "{to}");
        assert!(!receipt_goes(to, false, true, true), "{to}");
        // Off, but the library does not know yet: it would tell the sender.
        assert!(!receipt_goes(to, true, false, false), "{to}");
        assert!(!receipt_goes(to, false, false, false), "{to}");
    }
    for wanted in [true, false] {
        // Off, and whatsapp-rust knows: a person's message gets the
        // private form, for our own devices (#501, #834).
        assert!(receipt_goes(&person, wanted, false, true));
        // A list or a status has no private form.
        assert!(!receipt_goes(&list, wanted, false, true));
        assert!(!receipt_goes(&Jid::status_broadcast(), wanted, false, true));
    }
}

#[test]
fn a_spot_goes_out_as_a_location_and_comes_back_as_one() {
    let message = outgoing_location(-23.5505, -46.6333, None);
    let location = message.location_message.as_option().expect("a location");
    assert_eq!(location.degrees_latitude, Some(-23.5505));
    assert_eq!(location.degrees_longitude, Some(-46.6333));
    assert_eq!(location.is_live, None, "a spot is not a share that moves");
    assert_eq!(location.name, None);
    assert_eq!(location.address, None);

    // The reader on the other side reads the fields we wrote, so the spot
    // arrives as the spot.
    assert_eq!(
        classify(&message),
        Some(Content::Location {
            latitude: -23.5505,
            longitude: -46.6333,
            name: None,
            address: None,
        })
    );
}

#[test]
fn a_quoted_location_carries_the_quote_inside_it() {
    let message = outgoing_location(
        -23.5505,
        -46.6333,
        Some({
            let mut context = wa::ContextInfo::default();
            context.stanza_id = Some("quoted".to_owned());
            context
        }),
    );
    let context = context_of(&message).expect("location context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
}

#[tokio::test]
async fn a_spot_sent_while_offline_goes_back_to_the_dialog() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker
        .handle_command(Command::SendLocation {
            chat: receipt_tests::PEER.into(),
            latitude: -23.5505,
            longitude: -46.6333,
            quoting: None,
        })
        .await;
    if let Event::SendRefused {
        unsent: Unsent::Location {
            latitude,
            longitude,
        },
        reason,
        ..
    } = events.try_recv().unwrap()
    {
        assert_eq!(latitude, -23.5505);
        assert_eq!(longitude, -46.6333);
        assert_eq!(reason, Refusal::Offline);
    } else {
        panic!("a refusal carries the spot back to the dialog");
    }
}

/// A refused edit leaves the archive alone and puts the original back in
/// the bubble; a late answer to an older edit cannot replace a newer one,
/// and an edit from the phone wins over one still on its way from here.
#[test]
fn edits_reach_the_archive_only_once_whatsapp_accepts_them() {
    let (mut worker, events, _inbox, _wa) = receipt_tests::worker();
    let original = receipt_tests::own_message("edit-target", 1);
    let chat = original.chat.clone();
    let id = original.id.clone();
    worker.archive.insert_message(&original, None).unwrap();
    let stored = |worker: &Worker| worker.archive.message(&chat, &id).unwrap().unwrap();
    let text = |body: &str| (Content::text(body), Vec::new());
    let updates = |events: &std::sync::mpsc::Receiver<Event>| {
        std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                Event::MessageUpdated(message) => Some(message.content),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    let refused = worker.begin_edit(&chat, &id);
    worker.edit_settled(chat.clone(), id.clone(), refused, Err("refused".into()));
    assert_eq!(stored(&worker).content, original.content);
    assert!(!stored(&worker).edited);
    assert_eq!(
        updates(&events),
        vec![original.content.clone()],
        "the bubble gets the original back"
    );

    let older = worker.begin_edit(&chat, &id);
    let newer = worker.begin_edit(&chat, &id);
    worker.edit_settled(chat.clone(), id.clone(), older, Err("refused".into()));
    assert!(
        updates(&events).is_empty(),
        "a newer edit is still on its way"
    );
    worker.edit_settled(chat.clone(), id.clone(), newer, Ok(text("Newer")));
    let older = worker.begin_edit(&chat, &id);
    let newest = worker.begin_edit(&chat, &id);
    worker.edit_settled(chat.clone(), id.clone(), newest, Ok(text("Newest")));
    worker.edit_settled(chat.clone(), id.clone(), older, Ok(text("Late")));
    assert_eq!(stored(&worker).content, Content::text("Newest"));
    assert!(stored(&worker).edited);

    let pending = worker.begin_edit(&chat, &id);
    worker.edits.latest.remove(&(chat.clone(), id.clone()));
    worker.edit_settled(chat.clone(), id.clone(), pending, Ok(text("Stale")));
    assert_eq!(
        stored(&worker).content,
        Content::text("Newest"),
        "the phone's edit since stays"
    );
}

#[test]
fn sticker_messages_accept_quote_context() {
    let mut message = {
        let mut proto = wa::Message::default();
        proto.sticker_message = MessageField::some(wa::message::StickerMessage::default());
        proto
    };
    assert!(message.set_context_info({
        let mut proto = wa::ContextInfo::default();
        proto.stanza_id = Some("quoted".to_owned());
        proto
    }));

    let context = message
        .sticker_message
        .as_option()
        .and_then(|sticker| sticker.context_info.as_option())
        .expect("sticker context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
}

#[test]
fn missing_or_disabled_expiration_leaves_message_normal() {
    for expiration in [None, Some(0)] {
        let mut message = wa::Message::text("hello");
        assert_eq!(apply_ephemeral_expiration(&mut message, expiration), None);
        assert_eq!(message.get_ephemeral_expiration(), None);
    }
}

#[test]
fn configured_expiration_is_added_to_text() {
    for expiration in [86_400, 604_800, 7_776_000] {
        let mut message = wa::Message::text("hello");
        assert_eq!(
            apply_ephemeral_expiration(&mut message, Some(expiration)),
            Some(expiration)
        );
        assert_eq!(message.get_ephemeral_expiration(), Some(expiration));
    }
}

#[test]
fn ephemeral_reply_preserves_quote_context() {
    let mut message = outgoing_text(
        "reply".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("quoted".to_owned());
            proto
        }),
        &[],
    );

    apply_ephemeral_expiration(&mut message, Some(604_800));

    let context = context_of(&message).expect("context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
    assert_eq!(context.expiration, Some(604_800));
}

#[test]
fn ephemeral_media_preserves_caption() {
    let mut message = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("look".to_owned());
            proto
        });
        proto
    };

    apply_ephemeral_expiration(&mut message, Some(7_776_000));

    let image = message.image_message.as_option().expect("image");
    assert_eq!(image.caption.as_deref(), Some("look"));
    assert_eq!(
        image
            .context_info
            .as_option()
            .and_then(|info| info.expiration),
        Some(7_776_000)
    );
}
