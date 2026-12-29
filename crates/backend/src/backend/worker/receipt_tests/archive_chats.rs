//! Archived chats and the settings the phone keeps for them.

use super::*;

#[tokio::test]
async fn archive_sync_before_history_survives_replays() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let time = whatsapp_rust::wacore::time::now_utc();
    let archive = wa_events::ArchiveUpdate::builder()
        .jid(PEER.parse().unwrap())
        .timestamp(time)
        .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true))
        .action(Box::new({
            let mut proto = wa::sync_action_value::ArchiveChatAction::default();
            proto.archived = Some(true);
            proto
        }))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::ArchiveUpdate(archive)))
        .await;
    assert!(
        worker
            .archive
            .chat(PEER)
            .unwrap()
            .expect("sync creates the chat")
            .archived
    );
    // Neither missing nor stale history metadata unarchives the chat.
    worker.apply_history(history(0), true);
    assert!(worker.archive.chat(PEER).unwrap().unwrap().archived);
    let mut stale = history(0);
    stale.chats[0].archived = Some(false);
    worker.apply_history(stale, true);
    assert!(worker.archive.chat(PEER).unwrap().unwrap().archived);
    // Without an app-state version, history still decides.
    let other = history(0);
    let id = other.chats[0].id.clone();
    worker
        .archive
        .set_archived_at(&id, false, time.as_millis() + 1)
        .unwrap();
    assert!(!worker.archive.chat(PEER).unwrap().unwrap().archived);
}

#[test]
fn archive_range_names_the_newest_message() {
    let jid: Jid = PEER.parse().unwrap();
    let last = incoming("newest", 300);
    let range = archive_range(&jid, Some(&last));
    assert_eq!(range.last_message_timestamp, Some(300));
    assert_eq!(range.messages.len(), 1);
    assert_eq!(range.messages[0].timestamp, Some(300));
    assert_eq!(range.messages[0].key.id.as_deref(), Some("newest"));
}

#[test]
fn archive_range_leaves_local_call_entries_out() {
    let jid: Jid = PEER.parse().unwrap();
    let last = incoming(&format!("{}1", crate::model::CALL_ENTRY_PREFIX), 400);
    let range = archive_range(&jid, Some(&last));
    assert_eq!(range.last_message_timestamp, Some(400));
    assert!(range.messages.is_empty());
    let empty = archive_range(&jid, None);
    assert!(empty.messages.is_empty());
    assert!(empty.last_message_timestamp.is_some());
}

#[test]
fn the_archive_range_skips_sends_the_phone_never_got() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("theirs", 100), None, None);
    worker.store_message(
        Message {
            status: Delivery::Failed,
            ..own_message("failed", 200)
        },
        None,
        None,
    );
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("pending", 300)
        },
        None,
        None,
    );
    let newest = worker.newest_on_phone(PEER).unwrap().expect("a message");
    assert_eq!(newest.id, "theirs");
}

/// The archive range names no id CosmicZap invented: a timer notice gives
/// its time, like a local call entry, but no message key.
#[test]
fn archive_range_leaves_timer_notices_out() {
    let jid: Jid = PEER.parse().unwrap();
    let mut notice = incoming(&format!("{}1", crate::model::TIMER_NOTICE_PREFIX), 400);
    notice.content = Content::DisappearingTimer { seconds: 86_400 };
    let range = archive_range(&jid, Some(&notice));
    assert_eq!(range.last_message_timestamp, Some(400));
    assert!(
        range.messages.is_empty(),
        "the phone never had a message with this id"
    );
}

/// The timer notice is in the transcript but never answers what the phone's
/// newest message is, so archiving a chat names the real message before it.
#[test]
fn the_archive_range_skips_a_timer_notice_at_the_end() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("theirs", 100), None, None);
    let mut notice = incoming("cosmiczap-timer-setting", 400);
    notice.content = Content::DisappearingTimer { seconds: 86_400 };
    worker
        .archive
        .insert_message(&notice, None)
        .expect("timer notice");
    assert!(
        worker
            .archive
            .message(PEER, "cosmiczap-timer-setting")
            .expect("reads")
            .is_some(),
        "the notice stays in the transcript"
    );
    let newest = worker.newest_on_phone(PEER).unwrap().expect("a message");
    assert_eq!(newest.id, "theirs");
}

#[test]
fn the_archive_range_names_the_sender_in_a_group() {
    let group: Jid = "123-456@g.us".parse().unwrap();
    let last = Message {
        chat: "123-456@g.us".into(),
        sender: PEER.into(),
        ..incoming("theirs", 100)
    };
    let range = archive_range(&group, Some(&last));
    assert_eq!(range.messages.len(), 1);
    assert_eq!(range.messages[0].key.participant.as_deref(), Some(PEER));
    let untimed = archive_range(
        &group,
        Some(&Message {
            timestamp: 0,
            ..last
        }),
    );
    assert!(untimed.messages.is_empty());
    assert!(untimed.last_message_timestamp.is_some_and(|at| at > 0));
}

#[test]
fn history_archive_state_applies_until_the_phone_sends_its_own() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let mut archived = history(0);
    archived.chats[0].archived = Some(true);
    worker.apply_history(archived, true);
    assert!(worker.archive.chat(PEER).unwrap().unwrap().archived);
    worker.apply_history(history(0), true);
    assert!(
        worker.archive.chat(PEER).unwrap().unwrap().archived,
        "a chunk without archive metadata keeps the state"
    );
    let mut unarchived = history(0);
    unarchived.chats[0].archived = Some(false);
    worker.apply_history(unarchived, true);
    assert!(!worker.archive.chat(PEER).unwrap().unwrap().archived);
}

#[tokio::test]
async fn new_messages_unarchive_only_when_chats_are_not_kept_archived() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let archived = |worker: &Worker| worker.archive.chat(PEER).unwrap().unwrap().archived;
    worker.store_message(incoming("before", 100), None, None);
    worker.archive.set_archived_at(PEER, true, 200_000).unwrap();
    // Kept archived, the default, as CosmicZap always behaved.
    worker.store_message(incoming("kept", 300), None, None);
    assert!(archived(&worker));

    worker
        .handle_command(Command::SetKeepChatsArchived(false))
        .await;
    // A late delivery from before the archiving leaves it there, and so
    // does a duplicate of a message filed while it was kept.
    worker.store_message(incoming("late", 150), None, None);
    worker.store_message(incoming("kept", 300), None, None);
    assert!(archived(&worker));
    worker.store_message(incoming("new", 400), None, None);
    assert!(!archived(&worker));

    // An app-state archive after that message still applies, and our own
    // message sent later brings the chat back again.
    worker.archive.set_archived_at(PEER, true, 500_000).unwrap();
    assert!(archived(&worker));
    worker.store_message(own_message("reply", 600), None, None);
    assert!(!archived(&worker));
    let mut stale = history(0);
    stale.chats[0].archived = Some(true);
    worker.apply_history(stale, true);
    assert!(!archived(&worker), "history cannot undo it");
}

#[tokio::test]
async fn the_phones_keep_chats_archived_wins_over_settings() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let archived = |worker: &Worker| worker.archive.chat(PEER).unwrap().unwrap().archived;
    let setting = |unarchive: bool| {
        let mut action = wa::sync_action_value::UnarchiveChatsSetting::default();
        action.unarchive_chats = Some(unarchive);
        Arc::new(wa_events::Event::UnarchiveChatsSettingUpdate(
            wa_events::UnarchiveChatsSettingUpdate::builder()
                .unarchive_chats(unarchive)
                .timestamp(whatsapp_rust::wacore::time::now_utc())
                .action(Box::new(action))
                .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true))
                .build(),
        ))
    };
    worker.store_message(incoming("before", 100), None, None);
    worker.archive.set_archived_at(PEER, true, 200_000).unwrap();
    // Settings keep chats archived, but the phone does not.
    worker.handle_wa_event(setting(true)).await;
    worker.store_message(incoming("new", 300), None, None);
    assert!(!archived(&worker));

    // Now the phone keeps them, though Settings would not.
    worker.archive.set_archived_at(PEER, true, 400_000).unwrap();
    worker
        .handle_command(Command::SetKeepChatsArchived(false))
        .await;
    worker.handle_wa_event(setting(false)).await;
    worker.store_message(incoming("kept", 500), None, None);
    assert!(archived(&worker));
}

#[tokio::test]
async fn link_preview_setting_follows_the_phone() {
    let (mut worker, events, _inbox, _wa) = worker();
    let mut action = wa::sync_action_value::PrivacySettingDisableLinkPreviewsAction::default();
    action.is_previews_disabled = Some(true);
    worker
        .handle_wa_event(Arc::new(wa_events::Event::DisableLinkPreviewsUpdate(
            wa_events::DisableLinkPreviewsUpdate::builder()
                .previews_disabled(true)
                .timestamp(whatsapp_rust::wacore::time::now_utc())
                .action(Box::new(action))
                .sync_origin(
                    whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false),
                )
                .build(),
        )))
        .await;
    assert!(worker.link_previews.disabled);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::LinkPreviewsDisabled(true)))
    );
}

#[test]
fn an_unread_phone_setting_is_read_again_before_settings_decide() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.unarchive.keep_archived = true;
    // Stored by an earlier session, but unreadable at this one's start.
    worker.archive.set_unarchive_chats_at(true, 100).unwrap();
    worker.unarchive.phone_unread = true;
    assert!(
        !worker.keeps_chats_archived(),
        "the phone's stored setting decides"
    );
    assert!(!worker.unarchive.phone_unread);
}
