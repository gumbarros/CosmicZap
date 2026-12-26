//! Typing and recording states.

use super::*;

#[tokio::test]
async fn own_typing_is_hidden_in_self_direct_and_group_chats() {
    let (mut worker, events, _inbox, _wa) = worker();
    let device = ME.replacen('@', ":2@", 1);
    let own_lid = "9000001@lid";
    worker.own.lid = Some(own_lid.into());
    for (chat, sender) in [ME, PEER, "123-456@g.us"]
        .into_iter()
        .flat_map(|chat| [ME, device.as_str(), own_lid, PEER].map(|sender| (chat, sender)))
    {
        let presence = wa_events::ChatPresenceUpdate::builder()
            .source(MessageSource {
                chat: chat.parse().unwrap(),
                sender: sender.parse().unwrap(),
                is_group: chat.ends_with("@g.us"),
                ..Default::default()
            })
            .state(ChatActivity::Typing)
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::ChatPresence(presence)))
            .await;
    }
    let senders: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Typing { sender, .. } => Some(sender),
            _ => None,
        })
        .collect();
    assert_eq!(senders, [PEER, PEER, PEER]);
}

#[tokio::test]
async fn recording_audio_stays_distinct_from_typing() {
    let (mut worker, events, _inbox, _wa) = worker();
    for state in [
        ChatActivity::Typing,
        ChatActivity::RecordingAudio,
        ChatActivity::Idle,
    ] {
        let presence = wa_events::ChatPresenceUpdate::builder()
            .source(MessageSource {
                chat: PEER.parse().unwrap(),
                sender: PEER.parse().unwrap(),
                ..Default::default()
            })
            .state(state)
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::ChatPresence(presence)))
            .await;
    }
    let activities: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Typing { activity, .. } => Some(activity),
            _ => None,
        })
        .collect();
    assert_eq!(
        activities,
        [
            Some(crate::model::ChatActivity::Typing),
            Some(crate::model::ChatActivity::RecordingAudio),
            None,
        ]
    );
}

/// A message the phone already read still reaches the interface, without
/// notifying, so its sender's typing state ends.
#[test]
fn a_read_message_still_ends_its_senders_typing_state() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.store_message(own_message("reply", 200), None, None);
    while events.try_recv().is_ok() {}
    worker.store_message(incoming("late", 150), None, None);
    let notifies: Vec<bool> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Incoming { notify, .. } => Some(notify),
            _ => None,
        })
        .collect();
    assert_eq!(notifies, vec![false], "read on the phone: no notification");
}

/// A live message during history sync is still an arrival: it ends the
/// sender's typing state, while the quiet window keeps it from notifying.
#[test]
fn a_message_during_history_sync_still_ends_its_senders_typing_state() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.set_syncing(true);
    while events.try_recv().is_ok() {}
    worker.store_message(incoming("live", 300), None, None);
    let notifies: Vec<bool> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Incoming { notify, .. } => Some(notify),
            _ => None,
        })
        .collect();
    assert_eq!(notifies, vec![false], "the history window stays quiet");
}
