//! Messages delivered again, and revokes.

use super::*;

/// A live message as WhatsApp hands it over, from `sender` in `chat`.
fn delivered(
    chat: &str,
    sender: &str,
    id: &str,
    at: i64,
    message: wa::Message,
) -> (Arc<wa::Message>, MessageInfo) {
    let chat: Jid = chat.parse().unwrap();
    let info = MessageInfo {
        id: id.into(),
        source: MessageSource {
            is_group: chat.is_group(),
            chat,
            sender: sender.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(at).unwrap(),
        ..Default::default()
    };
    (Arc::new(message), info)
}

/// A deletion for everyone, or an edit to `edited`, of `target`.
fn change_of(target: &str, edited: Option<&str>) -> wa::Message {
    use wa::message::protocol_message::Type;
    let mut proto = wa::Message::default();
    proto.protocol_message = MessageField::some({
        let mut proto = wa::message::ProtocolMessage::default();
        proto.r#type = Some(match edited {
            Some(_) => Type::MESSAGE_EDIT,
            None => Type::REVOKE,
        });
        proto.key = MessageField::some({
            let mut proto = wa::MessageKey::default();
            proto.from_me = Some(false);
            proto.id = Some(target.into());
            proto
        });
        if let Some(text) = edited {
            proto.edited_message = MessageField::some(wa::Message::text(text));
        }
        proto
    });
    proto
}

#[test]
fn a_message_deleted_for_everyone_stays_deleted_when_it_is_delivered_again() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let now = crate::util::now();
    for (id, first) in [
        ("read", wa::Message::text("fixture")),
        // One that could not be opened before its sender deleted it.
        ("waiting", wa::Message::default()),
    ] {
        let (first, info) = delivered(PEER, PEER, id, now - 60, first);
        if id == "waiting" {
            worker.store_message(
                Message {
                    content: Content::Unsupported {
                        what: "waiting".into(),
                    },
                    ..incoming(id, now - 60)
                },
                None,
                None,
            );
        } else {
            worker.ingest(&first, &info);
        }
        let (revoke, revoke_info) = delivered(
            PEER,
            PEER,
            &format!("{id}-revoke"),
            now - 30,
            change_of(id, None),
        );
        worker.ingest(&revoke, &revoke_info);
        assert_eq!(
            worker.archive.message(PEER, id).unwrap().unwrap().content,
            Content::Revoked
        );
        for offline in [false, true] {
            let (again, mut info) =
                delivered(PEER, PEER, id, now - 60, wa::Message::text("fixture"));
            info.is_offline = offline;
            worker.ingest(&again, &info);
        }
        let (edit, edit_info) = delivered(
            PEER,
            PEER,
            &format!("{id}-edit"),
            now - 40,
            change_of(id, Some("changed fixture")),
        );
        worker.ingest(&edit, &edit_info);
        let stored = worker.archive.message(PEER, id).unwrap().unwrap();
        assert_eq!(stored.content, Content::Revoked, "{id}");
        assert!(!stored.edited);
        assert_eq!(worker.archive.raw(PEER, id).unwrap(), None, "{id}");
    }
}

#[test]
fn an_edited_message_keeps_its_edit_when_the_original_is_delivered_again() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let now = crate::util::now();
    let (original, info) = delivered(PEER, PEER, "m", now - 60, wa::Message::text("fixture"));
    worker.ingest(&original, &info);
    let (edit, edit_info) = delivered(
        PEER,
        PEER,
        "e",
        now - 30,
        change_of("m", Some("changed fixture")),
    );
    worker.ingest(&edit, &edit_info);
    worker.ingest(&original, &info);
    let stored = worker.archive.message(PEER, "m").unwrap().unwrap();
    assert_eq!(stored.content, Content::text("changed fixture"));
    assert!(stored.edited);
}

#[test]
fn a_status_taken_back_stays_gone_when_it_is_delivered_again() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let now = crate::util::now();
    let feed = "status@broadcast";
    let (post, info) = delivered(feed, PEER, "s", now - 60, wa::Message::text("fixture"));
    worker.ingest(&post, &info);
    assert_eq!(worker.archive.statuses().unwrap().len(), 1);
    let (revoke, revoke_info) = delivered(feed, PEER, "r", now - 30, change_of("s", None));
    worker.ingest(&revoke, &revoke_info);
    worker.ingest(&post, &info);
    assert!(worker.archive.statuses().unwrap().is_empty());
}

#[test]
fn an_admin_revoke_can_use_a_privacy_id_only_the_worker_knows() {
    let (mut worker, _e, _i, _w) = worker();
    worker.learn_lid("167650256810092", "4917663430455");
    let number: Jid = "4917663430455@s.whatsapp.net".parse().unwrap();
    let known = worker.known_lid(&number);
    assert_eq!(known.as_deref(), Some("167650256810092"));
    assert_eq!(
        keyed_participant(number, AddressingMode::Lid, known.as_deref()),
        Some("167650256810092@lid".parse::<Jid>().unwrap())
    );
    let lid: Jid = "167650256810092@lid".parse().unwrap();
    assert_eq!(worker.known_lid(&lid), None, "already a privacy id");
    let stranger: Jid = "4917600000000@s.whatsapp.net".parse().unwrap();
    assert_eq!(worker.known_lid(&stranger), None);
}
