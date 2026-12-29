//! Disappearing message timers.

use super::*;

#[test]
fn protocol_timer_badge_follows_enable_disable_and_ignores_stale_updates() {
    let (mut worker, events, _inbox, _wa) = worker();
    // What the archive holds, and what the badge shows: a timer the phone
    // turned off is stored as a zero and read as no timer at all.
    for (expiration, setting_time, envelope_time, stored, badge) in [
        (86_400, None, 200, Some(86_400), Some(86_400)),
        (0, None, 300, Some(0), None),
        (604_800, Some(250), 400, Some(0), None),
    ] {
        let raw = {
            let mut proto = wa::Message::default();
            proto.protocol_message = MessageField::some({
                let mut proto = wa::message::ProtocolMessage::default();
                proto.r#type = Some(wa::message::protocol_message::Type::EPHEMERAL_SETTING);
                proto.ephemeral_expiration = Some(expiration);
                proto.ephemeral_setting_timestamp = setting_time;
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
            timestamp: whatsapp_rust::wacore::time::from_secs(envelope_time).unwrap(),
            ..Default::default()
        };
        worker.ingest(&Arc::new(raw), &info);
        let chat = worker.archive.chat(PEER).unwrap().unwrap();
        assert_eq!(chat.ephemeral_expiration, stored);
        assert_eq!(chat.disappearing_timer(), badge);
        // What an outgoing message carries: a zero timer adds nothing.
        assert_eq!(worker.ephemeral_expiration(PEER), badge);
    }
    let badges: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::ChatUpdated(chat) if chat.id == PEER => Some(chat.disappearing_timer()),
            _ => None,
        })
        .collect();
    assert!(badges.contains(&Some(86_400)));
    assert_eq!(badges.last(), Some(&None));
}

#[tokio::test]
async fn group_timer_updates_work_before_history_and_keep_disable_versions() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    for (expiration, timestamp, stored, badge) in [
        (86_400, 200, Some(86_400), Some(86_400)),
        (0, 300, Some(0), None),
        (604_800, 250, Some(0), None),
    ] {
        let update = wa_events::GroupUpdate::builder()
            .group_jid(group.parse().unwrap())
            .timestamp(whatsapp_rust::wacore::time::from_secs(timestamp).unwrap())
            .addressing_mode(whatsapp_rust::types::message::AddressingMode::Pn)
            .action(Box::new(
                whatsapp_rust::wacore::stanza::groups::GroupNotificationAction::ephemeral()
                    .expiration(expiration)
                    .build(),
            ))
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::GroupUpdate(update)))
            .await;
        let chat = worker.archive.chat(group).unwrap().unwrap();
        assert_eq!(chat.ephemeral_expiration, stored, "stored at {timestamp}");
        assert_eq!(chat.disappearing_timer(), badge, "badge at {timestamp}");
    }
}

#[tokio::test]
async fn default_timer_notifications_never_rewrite_existing_chat_timers() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.ensure_chat(PEER, None);
    worker.archive.set_ephemeral(PEER, 604_800, 100).unwrap();
    for (from, duration, timestamp) in [
        (PEER, 86_400, 200),
        (ME, 86_400, 200),
        (ME, 0, 300),
        (ME, 604_800, 250),
    ] {
        let update = wa_events::DisappearingModeChanged::builder()
            .from(from.parse().unwrap())
            .duration(duration)
            .setting_timestamp(whatsapp_rust::wacore::time::from_secs(timestamp).unwrap())
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::DisappearingModeChanged(update)))
            .await;
    }
    assert_eq!(worker.ephemeral_expiration(PEER), Some(604_800));
    assert_eq!(worker.default_ephemeral_expiration(), Some(0));
    assert!(worker.archive.chat(ME).unwrap().is_none());
}
