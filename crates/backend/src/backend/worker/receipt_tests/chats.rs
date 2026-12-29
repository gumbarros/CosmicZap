//! Mutes, pins and locks synced from the phone.

use super::*;

#[test]
fn history_preserves_pin_time_and_distinguishes_missing_mute_metadata() {
    let chat = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.pinned = Some(1_700_000_000);
        proto.mute_end_time = Some(1_800_000_000);
        proto
    });
    assert_eq!(chat.pinned_at, Some(1_700_000_000_000));
    assert_eq!(chat.muted_until, Some(Some(1_800_000_000)));
    assert_eq!(chat.locked, None, "absence must preserve existing state");
    let chat = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.locked = Some(true);
        proto
    });
    assert_eq!(chat.locked, Some(true));
    for (end, expected) in [
        (None, None),
        (Some(0), Some(None)),
        (Some(u64::MAX), Some(Some(0))),
    ] {
        let chat = parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.mute_end_time = end;
            proto
        });
        assert_eq!(chat.muted_until, expected);
    }
}

#[tokio::test]
async fn history_keeps_a_channel_name_from_the_server() {
    let (mut worker, _events, _inbox, _wa) = worker();
    const CHANNEL: &str = "1@newsletter";
    worker
        .archive
        .ensure_chat(CHANNEL, &fallback_name(CHANNEL))
        .unwrap();
    worker
        .handle_command(Command::ChannelNames {
            generation: worker.channel_list_generation,
            names: vec![(CHANNEL.into(), "Fixture news".into())],
        })
        .await;
    let replay = ParsedHistory {
        chats: vec![parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = CHANNEL.into();
            proto.name = Some("Older name".into());
            proto.conversation_timestamp = Some(200);
            proto
        })],
        push_names: Vec::new(),
        lids: Vec::new(),
        stickers: Vec::new(),
    };
    worker.apply_history(replay, true);
    let chat = worker.archive.chat(CHANNEL).unwrap().unwrap();
    assert_eq!(chat.name, "Fixture news");
}

#[tokio::test]
async fn a_synced_mute_does_not_file_a_channel_we_do_not_have() {
    let (mut worker, _events, _inbox, _wa) = worker();
    const GONE: &str = "1@newsletter";
    const KEPT: &str = "2@newsletter";
    worker.archive.ensure_chat(KEPT, "Fixture news").unwrap();
    for channel in [GONE, KEPT] {
        let mute = wa_events::MuteUpdate::builder()
            .jid(channel.parse().unwrap())
            .timestamp(whatsapp_rust::wacore::time::now_utc())
            .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true))
            .action(Box::new({
                let mut proto = wa::sync_action_value::MuteAction::default();
                proto.muted = Some(true);
                proto.mute_end_timestamp = Some(-1);
                proto
            }))
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::MuteUpdate(mute)))
            .await;
    }
    assert!(worker.archive.chat(GONE).unwrap().is_none());
    let kept = worker.archive.chat(KEPT).unwrap().unwrap();
    assert_eq!(kept.muted_until, Some(0), "a channel we have still mutes");
}

#[tokio::test]
async fn mute_and_pin_sync_before_history_survive_replays_and_unsetting() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let time = whatsapp_rust::wacore::time::now_utc();
    for enabled in [true, false] {
        let mute = wa_events::MuteUpdate::builder()
            .jid(PEER.parse().unwrap())
            .timestamp(time)
            .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true))
            .action(Box::new({
                let mut proto = wa::sync_action_value::MuteAction::default();
                proto.muted = Some(enabled);
                proto.mute_end_timestamp = Some(-1);
                proto
            }))
            .build();
        let pin = wa_events::PinUpdate::builder()
            .jid(PEER.parse().unwrap())
            .timestamp(time)
            .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true))
            .action(Box::new({
                let mut proto = wa::sync_action_value::PinAction::default();
                proto.pinned = Some(enabled);
                proto
            }))
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::MuteUpdate(mute)))
            .await;
        worker
            .handle_wa_event(Arc::new(wa_events::Event::PinUpdate(pin)))
            .await;
        let before = worker
            .archive
            .chat(PEER)
            .unwrap()
            .expect("sync creates the chat");
        assert_eq!(before.muted_until, enabled.then_some(0));
        assert_eq!(before.pinned, enabled);
        assert_eq!(before.pinned_at, if enabled { time.as_millis() } else { 0 });

        let mut stale = history(0);
        stale.chats[0].pinned_at = Some(if enabled { 0 } else { 123_000 });
        stale.chats[0].muted_until = Some(if enabled { None } else { Some(0) });
        worker.apply_history(stale, true);
        let after = worker.archive.chat(PEER).unwrap().unwrap();
        assert_eq!(after.muted_until, before.muted_until);
        assert_eq!(after.pinned, before.pinned);
        assert_eq!(after.pinned_at, before.pinned_at);
    }
}

#[tokio::test]
async fn lock_sync_survives_stale_history_replay() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let time = whatsapp_rust::wacore::time::now_utc();
    let lock = wa_events::LockChatUpdate::builder()
        .jid(PEER.parse().unwrap())
        .timestamp(time)
        .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true))
        .action(Box::new({
            let mut proto = wa::sync_action_value::LockChatAction::default();
            proto.locked = Some(true);
            proto
        }))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::LockChatUpdate(lock)))
        .await;
    let before = worker
        .archive
        .chat(PEER)
        .unwrap()
        .expect("sync creates the chat");
    assert!(before.locked);

    // A history chunk cannot supersede a timestamped app-state update.
    worker.apply_history(history(0), true);
    assert!(worker.archive.chat(PEER).unwrap().unwrap().locked);
    let mut locked_history = history(0);
    locked_history.chats[0].locked = Some(false);
    worker.apply_history(locked_history, true);
    assert!(worker.archive.chat(PEER).unwrap().unwrap().locked);
}

#[test]
fn early_privacy_id_mute_reaches_the_canonical_chat_without_a_duplicate() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.ensure_chat(PEER_LID, None);
    worker.archive.set_muted_at(PEER_LID, Some(0), 200).unwrap();
    worker.learn_lid("167650256810092", "4917663430455");
    let mut snapshot = history(0);
    snapshot.chats[0].pinned_at = Some(123_000);
    worker.apply_history(snapshot, true);
    let chat = worker.archive.chat(PEER).unwrap().unwrap();
    assert_eq!(chat.muted_until, Some(0));
    assert!(chat.pinned, "missing pin sync must not block history's pin");
    worker.emit_chats();
    let chats = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Chats(chats) => Some(chats),
            _ => None,
        })
        .last()
        .unwrap();
    assert!(chats.iter().any(|chat| chat.id == PEER));
    assert!(!chats.iter().any(|chat| chat.id == PEER_LID));
    worker.archive.set_muted_at(PEER, None, 300).unwrap();
    worker
        .archive
        .put_lid("167650256810092", "4917663430455")
        .unwrap();
    assert_eq!(
        worker.archive.chat(PEER).unwrap().unwrap().muted_until,
        None
    );
}

#[test]
fn history_without_mute_metadata_preserves_the_existing_history_value() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let mut first = history(0);
    first.chats[0].muted_until = Some(Some(0));
    worker.apply_history(first, true);
    worker.apply_history(history(0), true);
    assert_eq!(
        worker.archive.chat(PEER).unwrap().unwrap().muted_until,
        Some(0)
    );
    let mut unmuted = history(0);
    unmuted.chats[0].muted_until = Some(None);
    worker.apply_history(unmuted, true);
    assert_eq!(
        worker.archive.chat(PEER).unwrap().unwrap().muted_until,
        None
    );
}
