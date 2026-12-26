//! Reading a message into what the chat shows.

use super::*;

#[test]
fn view_once_placeholders_say_they_open_only_on_the_phone() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    for (id, unavailable, expected) in [
        (
            "once",
            wa_events::UnavailableType::ViewOnce,
            Some(Content::PhoneOnly {
                view_once: true,
                live_location: false,
                once: None,
            }),
        ),
        (
            "bot",
            wa_events::UnavailableType::Bot,
            Some(Content::PhoneOnly {
                view_once: false,
                live_location: false,
                once: None,
            }),
        ),
        ("later", wa_events::UnavailableType::Unknown, None),
    ] {
        let info = MessageInfo {
            id: id.into(),
            source: MessageSource {
                chat: "200@s.whatsapp.net".parse().unwrap(),
                sender: "200@s.whatsapp.net".parse().unwrap(),
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(100).unwrap(),
            ..Default::default()
        };
        worker.ingest_undecryptable(&info, unavailable, wa_events::DecryptFailMode::Show);
        let stored = worker
            .archive
            .message("200@s.whatsapp.net", id)
            .unwrap()
            .unwrap()
            .content;
        match expected {
            Some(content) => assert_eq!(stored, content),
            None => assert!(matches!(stored, Content::Unsupported { .. })),
        }
    }
}
