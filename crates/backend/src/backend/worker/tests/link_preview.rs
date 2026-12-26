//! Link previews on outgoing and received text.

use super::*;
use crate::model::LinkPreview;

#[test]
fn link_previews_and_mentions_come_from_extended_text() {
    let message = {
        let mut proto = wa::Message::default();
        proto.extended_text_message = whatsapp_rust::prelude::MessageField::some({
            let mut proto = wa::message::ExtendedTextMessage::default();
            proto.text = Some("see spotifast.rocks @123456@lid".into());
            proto.matched_text = Some("https://spotifast.rocks/".into());
            proto.title = Some("spotifast.rocks".into());
            proto.description = Some("Spotify, native and fast".into());
            proto.context_info = whatsapp_rust::prelude::MessageField::some({
                let mut proto = wa::ContextInfo::default();
                proto.mentioned_jid = vec!["123456@lid".into()];
                proto
            });
            proto
        });
        proto
    };
    match classify(&message) {
        Some(Content::Text { preview, .. }) => {
            let preview = preview.expect("preview");
            assert_eq!(preview.url, "https://spotifast.rocks/");
            assert_eq!(preview.title.as_deref(), Some("spotifast.rocks"));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(mentioned_of(&message), vec!["123456@lid".to_owned()]);
}

fn composed_preview() -> crate::model::ComposedPreview {
    let mut jpeg = Vec::new();
    image::RgbImage::new(6, 4)
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg");
    crate::model::ComposedPreview {
        preview: LinkPreview {
            url: "https://ex.com/a".into(),
            title: Some("Example".into()),
            description: Some("An example page".into()),
        },
        thumbnail: Some(jpeg),
    }
}

#[test]
fn outgoing_preview_round_trips() {
    let p = composed_preview();
    let mut message = outgoing_text("look https://ex.com/a, ok".into(), None, &[]);
    attach_preview(&mut message, "https://ex.com/a", &p);
    assert_eq!(message.conversation, None);
    let extended = message.extended_text_message.as_option().expect("extended");
    assert_eq!(extended.text.as_deref(), Some("look https://ex.com/a, ok"));
    assert_eq!(extended.matched_text.as_deref(), Some("https://ex.com/a"));
    assert_eq!(extended.thumbnail_width, Some(6));
    assert_eq!(extended.thumbnail_height, Some(4));
    assert_eq!(
        classify(&message),
        Some(Content::Text {
            text: "look https://ex.com/a, ok".into(),
            preview: Some(p.preview.clone()),
        })
    );
    assert_eq!(thumbnail_of(&message), p.thumbnail);
}

#[test]
fn outgoing_preview_keeps_quote_and_mentions() {
    let mentions = vec![
        "491702222222@s.whatsapp.net".to_owned(),
        "491703333333@s.whatsapp.net".to_owned(),
    ];
    let mut quote = wa::ContextInfo::default();
    quote.stanza_id = Some("quoted".to_owned());
    let mut message = outgoing_text("hi https://ex.com/a".into(), Some(quote), &mentions);
    attach_preview(&mut message, "https://ex.com/a", &composed_preview());
    let context = context_of(&message).expect("context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
    assert_eq!(context.mentioned_jid, mentions);
}

#[tokio::test]
async fn outgoing_preview_is_attached_and_stored_only_for_the_first_link() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let text = "see https://ex.com/a, ok".to_owned();
    let (message, content, thumbnail) =
        worker.compose_text(text.clone(), None, &[], Some(composed_preview()));
    assert!(message.extended_text_message.is_set());
    assert!(matches!(
        content,
        Content::Text {
            preview: Some(_),
            ..
        }
    ));
    assert_eq!(thumbnail, composed_preview().thumbnail);
    // A text whose first link changed carries no stale card.
    let (message, content, thumbnail) = worker.compose_text(
        "see https://other.com/".into(),
        None,
        &[],
        Some(composed_preview()),
    );
    assert!(!message.extended_text_message.is_set());
    assert!(matches!(content, Content::Text { preview: None, .. }));
    assert_eq!(thumbnail, None);
    worker.link_previews.disabled = true;
    let (message, _, thumbnail) = worker.compose_text(text, None, &[], Some(composed_preview()));
    assert!(!message.extended_text_message.is_set());
    assert_eq!(thumbnail, None);
}

#[tokio::test]
async fn fetch_refused_while_disabled() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.link_previews.disabled = true;
    worker
        .handle_command(Command::FetchLinkPreview {
            url: "https://ex.com/a".into(),
        })
        .await;
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::LinkPreview { preview: None, .. }
    ));
    assert!(worker.link_previews.fetch.is_none());
}
