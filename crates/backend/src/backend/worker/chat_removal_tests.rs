use super::*;
use crate::model::{Content, Delivery};

const CHAT: &str = "4915700000001@s.whatsapp.net";

/// An incoming confirmation survives failed cleanup and recovers offline.
#[tokio::test]
async fn incoming_confirmation_is_recoverable_after_storage_failure() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);
    crate::archive::tests::set_message_deletion_failure(&worker.archive, true);
    worker
        .handle_wa_event(Arc::new(wa_events::Event::DeleteMessageForMeUpdate(
            wa_events::DeleteMessageForMeUpdate::builder()
                .chat_jid(CHAT.parse().unwrap())
                .message_id("m100".to_owned())
                .from_me(true)
                .timestamp(whatsapp_rust::wacore::time::now_utc())
                .action(Box::default())
                .sync_origin(
                    whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false),
                )
                .build(),
        )))
        .await;
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );
    assert_eq!(
        worker
            .archive
            .confirmed_message_removals(&worker.me())
            .unwrap()
            .len(),
        1
    );
    assert!(
        worker
            .archive
            .pending_message_removals(&worker.me())
            .unwrap()
            .is_empty()
    );
    assert!(worker.archive.message_removed(CHAT, "m100").unwrap());
    worker.apply_history(history(CHAT, &[100, 200]), false);
    crate::archive::tests::set_message_deletion_failure(&worker.archive, false);
    assert!(worker.client.is_none());
    worker.retry_confirmed_message_removals();
    assert_eq!(stored(&worker, CHAT), ["m200"]);
    assert!(
        worker
            .archive
            .confirmed_message_removals(&worker.me())
            .unwrap()
            .is_empty()
    );
    assert!(worker.archive.message_removed(CHAT, "m100").unwrap());
}

/// A callback from the old bot stays fenced even when delivered after unlink.
#[tokio::test]
async fn stale_incoming_deletion_does_not_repopulate_an_unlinked_archive() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let (sender, mut inbox) = mpsc::unbounded_channel();
    let old = UiEvents {
        sender: sender.clone(),
        generation: 0,
        session: worker.account_session,
    };
    worker.privacy.generation = 1;
    worker.archive.clear().unwrap();
    let deletion = |id: &str| {
        Arc::new(wa_events::Event::DeleteMessageForMeUpdate(
            wa_events::DeleteMessageForMeUpdate::builder()
                .chat_jid(CHAT.parse().unwrap())
                .message_id(id.to_owned())
                .from_me(true)
                .timestamp(whatsapp_rust::wacore::time::now_utc())
                .action(Box::default())
                .sync_origin(
                    whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false),
                )
                .build(),
        ))
    };
    wa_events::EventHandler::handle_event(&old, deletion("m100"));
    let RuntimeEvent::MessageRemoval { generation, event } = inbox.try_recv().unwrap() else {
        panic!("deletion must be session tagged");
    };
    worker.handle_session_deletion(generation, event).await;
    assert!(!worker.archive.message_removed(CHAT, "m100").unwrap());
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::MessageDeleted { .. }))
    );
    worker.apply_history(history(CHAT, &[100, 200]), true);
    assert_eq!(stored(&worker, CHAT), ["m100", "m200"]);
    let current = UiEvents {
        sender,
        generation: 1,
        session: worker.account_session,
    };
    wa_events::EventHandler::handle_event(&current, deletion("m200"));
    let RuntimeEvent::MessageRemoval { generation, event } = inbox.try_recv().unwrap() else {
        panic!("deletion must be session tagged");
    };
    worker.handle_session_deletion(generation, event).await;
    assert_eq!(stored(&worker, CHAT), ["m100"]);
    assert!(worker.archive.message_removed(CHAT, "m200").unwrap());
}

/// Mapping discovered after canonical acceptance also removes the old copy.
#[tokio::test]
async fn deletion_before_mapping_reconciles_the_original_copy() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);
    worker
        .archive
        .insert_message(
            &crate::archive::tests::message("9@lid", "m100", 100, true),
            None,
        )
        .unwrap();
    worker
        .archive
        .queue_message_removal(&worker.me(), "9@lid", "m100")
        .unwrap();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::DeleteMessageForMeUpdate(
            wa_events::DeleteMessageForMeUpdate::builder()
                .chat_jid(CHAT.parse().unwrap())
                .message_id("m100".to_owned())
                .from_me(true)
                .timestamp(whatsapp_rust::wacore::time::now_utc())
                .action(Box::default())
                .sync_origin(
                    whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false),
                )
                .build(),
        )))
        .await;
    events.try_iter().for_each(drop);
    worker.learn_lid("9", CHAT.split('@').next().unwrap());
    assert!(worker.archive.message("9@lid", "m100").unwrap().is_none());
    assert!(worker.archive.message_removed("9@lid", "m100").unwrap());
    assert!(
        worker
            .archive
            .pending_message_removals(&worker.me())
            .unwrap()
            .is_empty()
    );
    assert_eq!(stored(&worker, CHAT), ["m200"]);
    assert!(events.try_iter().any(|event| matches!(event, Event::MessageDeleted { chat, id } if chat == "9@lid" && id == "m100")));
}

/// Incoming acceptance cleans every alias even after the local reply is lost.
#[tokio::test]
async fn incoming_deletion_reconciles_all_known_aliases() {
    for source in [CHAT, "9@lid"] {
        let (mut worker, events, _, _) = receipt_tests::worker();
        worker.apply_history(history(CHAT, &[100, 200]), true);
        for lid in ["9@lid", "10@lid"] {
            worker
                .archive
                .insert_message(
                    &crate::archive::tests::message(lid, "m100", 100, true),
                    None,
                )
                .unwrap();
            worker
                .archive
                .queue_message_removal(&worker.me(), lid, "m100")
                .unwrap();
            worker
                .handle_command(Command::MessageDeletedForMe {
                    generation: 0,
                    chat: lid.into(),
                    id: "m100".into(),
                    outcome: MessageRemovalOutcome::Uncertain,
                })
                .await;
            worker.learn_lid(
                lid.split('@').next().unwrap(),
                CHAT.split('@').next().unwrap(),
            );
        }
        events.try_iter().for_each(drop);
        worker
            .handle_wa_event(Arc::new(wa_events::Event::DeleteMessageForMeUpdate(
                wa_events::DeleteMessageForMeUpdate::builder()
                    .chat_jid(source.parse().unwrap())
                    .message_id("m100".to_owned())
                    .from_me(true)
                    .timestamp(whatsapp_rust::wacore::time::now_utc())
                    .action(Box::default())
                    .sync_origin(
                        whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false),
                    )
                    .build(),
            )))
            .await;
        assert!(
            worker
                .archive
                .pending_message_removals(&worker.me())
                .unwrap()
                .is_empty()
        );
        let notified: HashSet<_> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::MessageDeleted { chat, id } if id == "m100" => Some(chat),
                _ => None,
            })
            .collect();
        for chat in [CHAT, "9@lid", "10@lid"] {
            assert!(worker.archive.message(chat, "m100").unwrap().is_none());
            assert!(worker.archive.message_removed(chat, "m100").unwrap());
            assert!(notified.contains(chat));
            worker
                .archive
                .insert_message(
                    &crate::archive::tests::message(chat, "m100", 100, true),
                    None,
                )
                .unwrap();
            assert!(worker.archive.message(chat, "m100").unwrap().is_none());
        }
        assert_eq!(stored(&worker, CHAT), ["m200"]);
    }
}

/// Lost acknowledgements retain intent and rows until acceptance is known.
#[tokio::test]
async fn uncertain_deletion_remains_recoverable() {
    use whatsapp_rust::AppStateError;
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100]), true);
    worker
        .archive
        .queue_message_removal(&worker.me(), CHAT, "m100")
        .unwrap();
    for error in [
        AppStateError::NotConnected,
        AppStateError::Internal("fixture lost acknowledgement".into()),
        AppStateError::InvalidRequest("no app state sync key available".into()),
    ] {
        worker
            .message_removals_in_flight
            .insert((CHAT.into(), "m100".into()));
        let outcome = message_removal_outcome(Err(error));
        assert_eq!(outcome, MessageRemovalOutcome::Uncertain);
        worker
            .handle_command(Command::MessageDeletedForMe {
                generation: 0,
                chat: CHAT.into(),
                id: "m100".into(),
                outcome,
            })
            .await;
        assert!(!worker.message_removal_in_flight(CHAT, "m100"));
        assert_eq!(stored(&worker, CHAT), ["m100"]);
        assert!(!worker.archive.message_removed(CHAT, "m100").unwrap());
        worker.retry_message_removals();
        assert_eq!(
            worker
                .archive
                .pending_message_removals(&worker.me())
                .unwrap()
                .len(),
            1
        );
    }
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::MessageDeleted { .. }))
    );
    let outcome = message_removal_outcome(Ok(()));
    assert_eq!(outcome, MessageRemovalOutcome::Accepted);
    worker
        .handle_command(Command::MessageDeletedForMe {
            generation: 0,
            chat: CHAT.into(),
            id: "m100".into(),
            outcome,
        })
        .await;
    assert!(
        worker
            .archive
            .pending_message_removals(&worker.me())
            .unwrap()
            .is_empty()
    );
    assert!(stored(&worker, CHAT).is_empty());
    assert!(worker.archive.message_removed(CHAT, "m100").unwrap());
}

#[tokio::test]
async fn deletion_resolves_a_mapping_known_only_to_the_protocol_library() {
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        &directory.path().join("fixture.db").to_string_lossy(),
    )
    .await
    .unwrap();
    // Build only: never run or spawn this bot, so the fixture stays offline.
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    let client = bot.client();
    client
        .add_lid_pn_mapping(
            "100000000001",
            "4915700000001",
            whatsapp_rust::wacore::types::lid_pn::LearningSource::Usync,
        )
        .await
        .unwrap();
    let (mut worker, _, _, _) = receipt_tests::worker();
    worker.client = Some(client);
    assert!(worker.lid_to_pn.is_empty());
    assert_eq!(
        worker
            .canonical_sync_chat(&"100000000001@lid".parse().unwrap())
            .await,
        CHAT
    );
    assert_eq!(
        worker.lid_to_pn.get("100000000001").map(String::as_str),
        Some("4915700000001")
    );
}

/// A disappearing-messages change from a chat addressed only by its
/// privacy id, whose mapping the library knows and we did not, lands in
/// the chat with the phone number, not in a second "Unknown" one (#1257).
#[tokio::test]
async fn a_message_from_a_privacy_id_the_library_maps_joins_the_phone_chat() {
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        &directory.path().join("fixture.db").to_string_lossy(),
    )
    .await
    .unwrap();
    // Build only: never run or spawn this bot, so the fixture stays offline.
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    let client = bot.client();
    client
        .add_lid_pn_mapping(
            "100000000001",
            "4915700000001",
            whatsapp_rust::wacore::types::lid_pn::LearningSource::Usync,
        )
        .await
        .unwrap();
    let (mut worker, _, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100]), true);
    worker.client = Some(client);
    let lid: Jid = "100000000001@lid".parse().unwrap();
    let mut protocol = wa::message::ProtocolMessage::default();
    protocol.r#type = Some(wa::message::protocol_message::Type::EPHEMERAL_SETTING);
    protocol.ephemeral_expiration = Some(0);
    protocol.ephemeral_setting_timestamp = Some(300);
    let mut message = wa::Message::default();
    message.protocol_message = protocol.into();
    let info = MessageInfo {
        id: "TIMER1".into(),
        source: MessageSource {
            chat: lid.clone(),
            sender: lid,
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(300).unwrap(),
        ..Default::default()
    };
    let inbound = wa_events::InboundMessage::builder()
        .message(Arc::new(message))
        .info(Arc::new(info))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::Messages(
            wa_events::MessageBatch::builder()
                .messages(vec![inbound].into())
                .origin(wa_events::BatchOrigin::Live)
                .build(),
        )))
        .await;
    assert!(worker.archive.chat("100000000001@lid").unwrap().is_none());
    let notice = format!("{}TIMER1", crate::model::TIMER_NOTICE_PREFIX);
    assert!(worker.archive.message(CHAT, &notice).unwrap().is_some());
}

#[tokio::test]
async fn live_deletion_with_an_empty_range_removes_the_cached_chat() {
    for timestamp in [None, Some(0), Some(200), Some(200_000_000_000)] {
        let (mut worker, events, _, _) = receipt_tests::worker();
        worker.apply_history(history(CHAT, &[100, 200]), true);
        while events.try_recv().is_ok() {}
        worker
            .handle_wa_event(Arc::new(wa_events::Event::DeleteChatUpdate(
                wa_events::DeleteChatUpdate::builder()
                    .jid(CHAT.parse().unwrap())
                    .delete_media(false)
                    .timestamp(whatsapp_rust::wacore::time::from_secs(300).unwrap())
                    .action(Box::new({
                        let mut proto = wa::sync_action_value::DeleteChatAction::default();
                        proto.message_range = Some({
                            let mut proto =
                                wa::sync_action_value::SyncActionMessageRange::default();
                            proto.last_message_timestamp = timestamp;
                            proto
                        })
                        .into();
                        proto
                    }))
                    .sync_origin(
                        whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false),
                    )
                    .build(),
            )))
            .await;
        assert!(worker.archive.chat(CHAT).unwrap().is_none());
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .any(|event| matches!(event, Event::ChatRemoved { chat } if chat == CHAT))
        );
    }
}

/// A history chunk holding one chat with a message at each timestamp.
pub(super) fn history(chat: &str, timestamps: &[i64]) -> ParsedHistory {
    ParsedHistory {
        chats: vec![ParsedChat {
            diagnostics: HistoryDiagnostics::default(),
            id: chat.to_owned(),
            name: Some("Somebody".into()),
            unread: None,
            marked_unread: None,
            archived: None,
            pinned_at: None,
            muted_until: None,
            locked: None,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            last_activity: timestamps.iter().copied().max().unwrap_or(0),
            pn_jid: None,
            lid_jid: None,
            more_on_phone: None,
            messages: timestamps
                .iter()
                .map(|&at| ParsedMessage {
                    id: format!("m{at}"),
                    sender: Some(chat.to_owned()),
                    from_me: false,
                    push_name: None,
                    timestamp: at,
                    history_order: None,
                    edited: false,
                    content: Content::text(format!("sent at {at}")),
                    status: Delivery::None,
                    quoted: None,
                    reactions: Vec::new(),
                    mentions: Vec::new(),
                    forwarded: false,
                    thumbnail: None,
                    raw: Vec::new(),
                    poll_secret: None,
                    poll_votes: Vec::new(),
                    receipts: Vec::new(),
                    sealed_edit: None,
                    edit_id: None,
                })
                .collect(),
            revoked: Vec::new(),
            clips: Vec::new(),
            poll_updates: Vec::new(),
            reactions: Vec::new(),
            pins: Vec::new(),
        }],
        push_names: Vec::new(),
        lids: Vec::new(),
        stickers: Vec::new(),
    }
}

fn stored(worker: &Worker, chat: &str) -> Vec<String> {
    worker
        .archive
        .messages(chat, None, 50)
        .expect("messages")
        .into_iter()
        .map(|message| message.id)
        .collect()
}

#[test]
fn history_that_arrives_after_a_deletion_does_not_bring_the_chat_back() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);
    assert!(worker.archive.chat(CHAT).expect("chat").is_some());

    worker.remove_chat(CHAT, 200, false);
    // A phone-history page requested before the deletion lands afterwards.
    worker.apply_history(history(CHAT, &[50, 150, 200]), false);
    assert!(worker.archive.chat(CHAT).expect("chat").is_none());

    // A message sent after the deletion reopens the chat, as on the phone.
    worker.apply_history(history(CHAT, &[300]), false);
    assert_eq!(stored(&worker, CHAT), ["m300"]);
}

#[test]
fn history_that_arrives_after_a_clear_does_not_refill_the_chat() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);

    assert!(worker.empty_chat(CHAT, 200, false, false));
    worker.apply_history(history(CHAT, &[150]), false);
    assert!(worker.archive.chat(CHAT).expect("chat").is_some());
    assert!(stored(&worker, CHAT).is_empty());

    worker.apply_history(history(CHAT, &[300]), false);
    assert_eq!(stored(&worker, CHAT), ["m300"]);
}

#[tokio::test]
/// Offline and refused account writes keep the row; acceptance blocks replay.
async fn individual_deletion_waits_for_sync_and_blocks_replay() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);
    worker
        .handle_command(Command::DeleteLocal {
            chat: CHAT.into(),
            id: "m100".into(),
        })
        .await;
    assert_eq!(stored(&worker, CHAT), ["m100", "m200"]);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );
    worker
        .handle_command(Command::MessageDeletedForMe {
            generation: 0,
            chat: CHAT.into(),
            id: "m100".into(),
            outcome: MessageRemovalOutcome::Uncertain,
        })
        .await;
    assert_eq!(stored(&worker, CHAT), ["m100", "m200"]);
    worker
        .handle_command(Command::MessageDeletedForMe {
            generation: 0,
            chat: CHAT.into(),
            id: "m100".into(),
            outcome: MessageRemovalOutcome::Accepted,
        })
        .await;
    assert_eq!(stored(&worker, CHAT), ["m200"]);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::MessageDeleted { id, .. } if id == "m100"))
    );
    worker.apply_history(history(CHAT, &[100, 200]), false);
    worker.store_message(
        crate::archive::tests::message(CHAT, "m100", 100, false),
        None,
        None,
    );
    assert_eq!(stored(&worker, CHAT), ["m200"]);
}

#[tokio::test]
/// An incoming deletion may precede the phone's first history page.
async fn phone_deletion_before_history_prevents_message_import() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker
        .handle_wa_event(Arc::new(
            whatsapp_rust::types::events::Event::DeleteMessageForMeUpdate(
                whatsapp_rust::types::events::DeleteMessageForMeUpdate::builder()
                    .chat_jid(CHAT.parse().unwrap())
                    .message_id("m100".to_owned())
                    .from_me(false)
                    .timestamp(whatsapp_rust::wacore::time::now_utc())
                    .action(Box::default())
                    .sync_origin(
                        whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true),
                    )
                    .build(),
            ),
        ))
        .await;
    worker.apply_history(history(CHAT, &[100, 200]), true);
    assert_eq!(stored(&worker, CHAT), ["m200"]);
}

/// A deletion says what it did to the copy here, for the phone's log line.
#[test]
fn a_deletion_reports_what_it_found_here() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);
    worker
        .archive
        .set_content(CHAT, "m200", &Content::Revoked, false)
        .unwrap();
    assert_eq!(
        worker.delete_message_here(CHAT, "m100"),
        RemovalHere::Removed { revoked: false }
    );
    assert_eq!(
        worker.delete_message_here(CHAT, "m200"),
        RemovalHere::Removed { revoked: true }
    );
    assert_eq!(
        worker.delete_message_here(CHAT, "m300"),
        RemovalHere::NotFound
    );
    assert!(stored(&worker, CHAT).is_empty());
}

/// Late mappings remove an already visible canonical copy and notify the UI.
#[test]
fn privacy_mapping_updates_visible_deletions() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);
    worker.archive.delete_message("9@lid", "m100").unwrap();
    worker.learn_lid("9", CHAT.split('@').next().unwrap());
    assert_eq!(stored(&worker, CHAT), ["m200"]);
    assert!(events.try_iter().any(
        |event| matches!(event, Event::MessageDeleted { chat, id } if chat == CHAT && id == "m100")
    ));
}

/// A completion from an unlinked account cannot delete the new account's row.
#[tokio::test]
async fn stale_deletion_completion_preserves_the_current_account() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100]), true);
    worker
        .archive
        .queue_message_removal(&worker.me(), CHAT, "m100")
        .unwrap();
    worker.privacy.generation = 1;
    worker
        .handle_command(Command::MessageDeletedForMe {
            generation: 0,
            chat: CHAT.into(),
            id: "m100".into(),
            outcome: MessageRemovalOutcome::Accepted,
        })
        .await;
    assert_eq!(stored(&worker, CHAT), ["m100"]);
    assert_eq!(
        worker
            .archive
            .pending_message_removals(&worker.me())
            .unwrap()
            .len(),
        1
    );
    worker.retry_message_removals();
    assert_eq!(
        worker
            .archive
            .pending_message_removals(&worker.me())
            .unwrap()
            .len(),
        1,
        "offline recovery keeps the intent"
    );
    worker
        .handle_command(Command::MessageDeletedForMe {
            generation: 1,
            chat: CHAT.into(),
            id: "m100".into(),
            outcome: MessageRemovalOutcome::Accepted,
        })
        .await;
    assert!(stored(&worker, CHAT).is_empty());
    assert!(
        worker
            .archive
            .pending_message_removals(&worker.me())
            .unwrap()
            .is_empty()
    );
}

/// A mapping learned during a request updates both identities on acceptance.
#[tokio::test]
async fn in_flight_deletion_follows_a_new_privacy_mapping() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let lid = "9@lid";
    worker.apply_history(history(CHAT, &[100, 200]), true);
    worker
        .archive
        .insert_message(
            &crate::archive::tests::message(lid, "m100", 100, true),
            None,
        )
        .unwrap();
    worker
        .archive
        .queue_message_removal(&worker.me(), lid, "m100")
        .unwrap();
    worker
        .message_removals_in_flight
        .insert((lid.into(), "m100".into()));
    worker.learn_lid("9", CHAT.split('@').next().unwrap());
    assert!(worker.message_removal_in_flight(CHAT, "m100"));
    events.try_iter().for_each(drop);
    worker
        .handle_command(Command::DeleteLocal {
            chat: CHAT.into(),
            id: "m100".into(),
        })
        .await;
    worker.retry_message_removals();
    assert!(
        events.try_iter().next().is_none(),
        "overlapping attempts never reach the client"
    );
    worker
        .handle_command(Command::MessageDeletedForMe {
            generation: 0,
            chat: lid.into(),
            id: "m100".into(),
            outcome: MessageRemovalOutcome::Accepted,
        })
        .await;
    assert!(!worker.message_removal_in_flight(CHAT, "m100"));
    assert!(worker.archive.message_removed(CHAT, "m100").unwrap());
    assert!(worker.archive.message_removed(lid, "m100").unwrap());
    assert_eq!(stored(&worker, CHAT), ["m200"]);
    assert!(
        worker
            .archive
            .pending_message_removals(&worker.me())
            .unwrap()
            .is_empty()
    );
    assert!(events.try_iter().any(
        |event| matches!(event, Event::MessageDeleted { chat, id } if chat == CHAT && id == "m100")
    ));
    worker.apply_history(history(CHAT, &[100, 200]), false);
    assert_eq!(stored(&worker, CHAT), ["m200"]);
}

/// Recovery never submits a surviving request belonging to another account.
#[test]
fn deletion_recovery_skips_other_accounts() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100]), true);
    worker
        .archive
        .queue_message_removal("old-account", CHAT, "m100")
        .unwrap();
    events.try_iter().for_each(drop);
    worker.retry_message_removals();
    assert!(events.try_iter().next().is_none());
    assert_eq!(
        worker
            .archive
            .pending_message_removals("old-account")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(stored(&worker, CHAT), ["m100"]);
}

/// Own group messages use the account deletion event without a participant key.
#[tokio::test]
async fn own_group_deletion_keeps_other_messages_and_other_chats() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let group = "1-1@g.us";
    let other = "2-2@g.us";
    for chat in [group, other] {
        worker.archive.ensure_chat(chat, "Synthetic group").unwrap();
        for id in ["own", "kept"] {
            worker
                .archive
                .insert_message(&crate::archive::tests::message(chat, id, 100, true), None)
                .unwrap();
        }
    }
    worker
        .handle_wa_event(Arc::new(wa_events::Event::DeleteMessageForMeUpdate(
            wa_events::DeleteMessageForMeUpdate::builder()
                .chat_jid(group.parse().unwrap())
                .message_id("own".to_owned())
                .from_me(true)
                .timestamp(whatsapp_rust::wacore::time::now_utc())
                .action(Box::default())
                .sync_origin(
                    whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false),
                )
                .build(),
        )))
        .await;
    assert_eq!(stored(&worker, group), ["kept"]);
    assert_eq!(stored(&worker, other).len(), 2);
    assert!(events.try_iter().any(
        |event| matches!(event, Event::MessageDeleted { chat, id } if chat == group && id == "own")
    ));
    worker.store_message(
        crate::archive::tests::message(group, "own", 100, true),
        None,
        None,
    );
    assert_eq!(stored(&worker, group), ["kept"]);
}

/// A deletion that keeps the newer messages takes older pictures,
/// documents and links with it, so the info panel is told; a deletion
/// that removes the chat closes the panel through `ChatRemoved`.
#[test]
fn a_partial_deletion_reports_a_media_change() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.archive.ensure_chat(CHAT, "Somebody").expect("chat");
    let mut photo = crate::archive::tests::message(CHAT, "photo", 100, false);
    photo.content = crate::model::Content::Image {
        motion: None,
        caption: None,
        media: crate::model::Media {
            album: None,
            mime: "image/jpeg".into(),
            size: 1,
            width: None,
            height: None,
            path: None,
            state: Default::default(),
        },
    };
    worker.store_message(photo, None, None);
    let text = crate::archive::tests::message(CHAT, "text", 300, false);
    worker.store_message(text, None, None);
    let changes = |events: &std::sync::mpsc::Receiver<Event>| -> Vec<String> {
        events
            .try_iter()
            .filter_map(|event| match event {
                Event::ChatSharedChanged(chat) => Some(chat),
                _ => None,
            })
            .collect()
    };
    changes(&events);
    worker.remove_chat(CHAT, 200, false);
    assert_eq!(stored(&worker, CHAT), ["text"], "the newer text survives");
    assert_eq!(changes(&events), [CHAT], "the deleted picture is reported");
    worker.remove_chat(CHAT, i64::MAX, false);
    assert!(worker.archive.chat(CHAT).expect("chat").is_none());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::ChatRemoved { chat } if chat == CHAT)),
        "a full removal closes the panel through ChatRemoved"
    );
}

#[test]
fn a_live_message_older_than_the_deletion_is_dropped() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.archive.ensure_chat(CHAT, "Somebody").expect("chat");
    worker.remove_chat(CHAT, 200, false);

    let late = crate::archive::tests::message(CHAT, "late", 150, false);
    worker.store_message(late, None, None);
    assert!(worker.archive.chat(CHAT).expect("chat").is_none());

    let fresh = crate::archive::tests::message(CHAT, "fresh", 250, false);
    worker.store_message(fresh, None, None);
    assert_eq!(stored(&worker, CHAT), ["fresh"]);
}

#[test]
fn a_deleted_group_is_no_longer_asked_for_metadata() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let group = "1-1@g.us";
    worker.archive.ensure_chat(group, "Group").expect("chat");
    worker.request_group_info(group, false);
    assert_eq!(worker.group_info.queue.len(), 1);

    worker.remove_chat(group, 100, false);
    assert!(worker.group_info.queue.is_empty());
    assert!(!worker.group_info.requested.contains(group));

    // A request already out fails afterwards and schedules a retry; once
    // due, the group is gone and nothing is asked again.
    worker.handle_failed_group(group.to_owned(), false);
    for (due, _) in &mut worker.group_info.retry {
        *due = Instant::now();
    }
    worker.pump_group_info();
    assert!(worker.group_info.queue.is_empty());
    assert!(worker.group_info.retry.is_empty());
}

#[tokio::test]
async fn a_chat_is_deleted_here_only_after_the_phone_deleted_it() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.archive.ensure_chat(CHAT, "Somebody").expect("chat");

    // Without a phone connection nothing is deleted anywhere.
    worker
        .handle_command(Command::DeleteChat(CHAT.into()))
        .await;
    assert!(worker.archive.chat(CHAT).expect("chat").is_some());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );

    worker
        .handle_command(Command::ChatDeleted {
            session: worker.account_session,
            chat: CHAT.into(),
            deleted: false,
            through: 200,
        })
        .await;
    assert!(worker.archive.chat(CHAT).expect("chat").is_some());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );

    worker
        .handle_command(Command::ChatDeleted {
            session: worker.account_session,
            chat: CHAT.into(),
            deleted: true,
            through: 200,
        })
        .await;
    assert!(worker.archive.chat(CHAT).expect("chat").is_none());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::ChatRemoved { chat } if chat == CHAT))
    );
}

#[tokio::test]
async fn delete_chat_refuses_when_its_messages_cannot_be_read() {
    let (mut worker, events, mut inbox, _) = receipt_tests::worker();
    let directory = tempfile::tempdir().unwrap();
    worker.client = Some(tests::offline_client(&directory).await);
    worker.apply_history(history(CHAT, &[100, 200]), true);
    crate::archive::tests::set_message_read_failure(&worker.archive, true);
    assert!(worker.archive.messages(CHAT, None, 1).is_err());

    worker
        .handle_command(Command::DeleteChat(CHAT.into()))
        .await;

    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Error(error) if error == "Could not read this chat's messages. Try again"
    )));
    tokio::task::yield_now().await;
    assert!(inbox.try_recv().is_err());

    crate::archive::tests::set_message_read_failure(&worker.archive, false);
    assert!(worker.archive.chat(CHAT).unwrap().is_some());
    assert_eq!(stored(&worker, CHAT), ["m100", "m200"]);
}

#[tokio::test]
async fn a_chat_is_cleared_here_only_after_the_phone_cleared_it() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200]), true);

    // Without a phone connection nothing is cleared anywhere.
    worker.handle_command(Command::ClearChat(CHAT.into())).await;
    assert_eq!(stored(&worker, CHAT), ["m100", "m200"]);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );

    worker
        .handle_command(Command::ChatCleared {
            session: worker.account_session,
            chat: CHAT.into(),
            cleared: false,
            through: 200,
        })
        .await;
    assert_eq!(stored(&worker, CHAT), ["m100", "m200"]);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );

    worker
        .handle_command(Command::ChatCleared {
            session: worker.account_session,
            chat: CHAT.into(),
            cleared: true,
            through: 200,
        })
        .await;
    // The chat stays listed; only its messages go.
    assert!(worker.archive.chat(CHAT).expect("chat").is_some());
    assert!(stored(&worker, CHAT).is_empty());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::ChatCleared { chat, .. } if chat == CHAT))
    );
}

#[tokio::test]
async fn clearing_a_chat_preserves_starred_messages_and_honors_delete_starred() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(history(CHAT, &[100, 200, 300]), true);
    worker.archive.star(CHAT, "m200", 250).expect("star");

    worker
        .handle_command(Command::ChatCleared {
            session: worker.account_session,
            chat: CHAT.into(),
            cleared: true,
            through: 300,
        })
        .await;
    assert_eq!(stored(&worker, CHAT), ["m200"]);
    assert!(
        worker
            .archive
            .starred_ids(CHAT)
            .expect("stars")
            .contains("m200")
    );
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::ChatCleared {
            chat,
            delete_starred: false,
            kept_starred: true,
            ..
        } if chat == CHAT
    )));

    // A phone clear that explicitly asks to delete starred messages removes them too.
    assert!(worker.empty_chat(CHAT, 300, false, true));
    assert!(stored(&worker, CHAT).is_empty());
    assert!(worker.archive.starred_ids(CHAT).expect("stars").is_empty());
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::ChatCleared {
            chat,
            delete_starred: true,
            kept_starred: false,
            ..
        } if chat == CHAT
    )));
}

/// A boundary that cannot be read is not `now`: clearing the phone through
/// a guessed time would leave the two sides apart while the dialog said
/// they matched. An archive with no messages still has one.
#[test]
fn a_boundary_that_cannot_be_read_is_not_guessed() {
    assert_eq!(
        clear_boundary(Err(rusqlite::Error::QueryReturnedNoRows)),
        None,
        "no boundary means nothing is cleared anywhere"
    );
    let empty: Vec<Message> = Vec::new();
    assert!(
        clear_boundary(Ok(empty)).is_some(),
        "an empty archive clears through now"
    );
}

#[tokio::test]
async fn a_late_star_event_does_not_cancel_the_inflight_request() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const CHAT: &str = "1@s.whatsapp.net";
    worker.archive.ensure_chat(CHAT, "Ada").unwrap();
    let now = whatsapp_rust::wacore::time::now_utc();
    worker
        .archive
        .star(CHAT, "m1", now.as_secs() + 10_000)
        .unwrap();
    worker
        .stars
        .generation
        .insert((CHAT.into(), "m1".into()), 3);
    let stale = wa_events::StarUpdate::builder()
        .chat_jid(CHAT.parse().unwrap())
        .message_id("m1".into())
        .from_me(false)
        .timestamp(now)
        .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false))
        .action(Box::new({
            let mut action = wa::sync_action_value::StarAction::default();
            action.starred = Some(false);
            action
        }))
        .build();
    worker.star_update(&stale);
    assert_eq!(
        worker
            .stars
            .generation
            .get(&(CHAT.into(), "m1".into()))
            .copied(),
        Some(3)
    );
    assert!(worker.archive.starred_ids(CHAT).unwrap().contains("m1"));
}

#[tokio::test]
async fn a_star_answer_from_the_previous_account_does_not_write() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const CHAT: &str = "1@s.whatsapp.net";
    worker.archive.ensure_chat(CHAT, "Ada").unwrap();
    // The request that is about to answer belongs to the account that
    // left. The next account starts its own generations at one, so the
    // generation alone cannot tell the two apart.
    worker.stars.session = 0;
    worker
        .stars
        .generation
        .insert((CHAT.into(), "m1".into()), 1);
    worker.stars.session = 1;
    worker
        .handle_command(Command::Starred {
            chat: CHAT.into(),
            message: "m1".into(),
            starred: true,
            generation: 1,
            session: 0,
            result: Ok(()),
        })
        .await;
    assert!(worker.archive.starred_ids(CHAT).unwrap().is_empty());
}

/// The same for a pin: an answer that outlives a logout belongs to the
/// account that left.
#[tokio::test]
async fn a_pin_answer_from_the_previous_account_does_not_write() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const CHAT: &str = "1@s.whatsapp.net";
    worker.archive.ensure_chat(CHAT, "Ada").unwrap();
    worker
        .archive
        .insert_message(
            &crate::archive::tests::message(CHAT, "m1", 100, false),
            None,
        )
        .unwrap();
    worker.stars.session = 1;
    worker.pin_generation.insert((CHAT.into(), "m1".into()), 1);
    worker
        .handle_command(Command::MessagePinned {
            chat: CHAT.into(),
            message: "m1".into(),
            duration: Some(crate::model::PinDuration::Days7),
            at: 100,
            generation: 1,
            session: 0,
            expires_at: i64::MAX,
            result: Ok(()),
        })
        .await;
    assert!(worker.archive.pinned_ids(CHAT, 200).unwrap().is_empty());
}

#[test]
fn wire_pin_duration_matches_all_three_whatsapp_choices() {
    assert!(matches!(
        wire_pin_duration(crate::model::PinDuration::Hours24),
        PinDuration::Hours24
    ));
    assert!(matches!(
        wire_pin_duration(crate::model::PinDuration::Days7),
        PinDuration::Days7
    ));
    assert!(matches!(
        wire_pin_duration(crate::model::PinDuration::Always),
        PinDuration::Always
    ));
    assert_eq!(crate::model::PinDuration::Hours24.expires_at(5), 86_405);
    assert_eq!(crate::model::PinDuration::Days7.expires_at(5), 604_805);
    assert_eq!(crate::model::PinDuration::Always.expires_at(5), i64::MAX);
}

#[tokio::test]
async fn set_pin_computes_and_persists_expiry_for_each_duration() {
    let (mut worker, events, mut inbox, _) = receipt_tests::worker();
    const CHAT: &str = "1@s.whatsapp.net";
    const AT: i64 = 1_700_000_000;
    worker.archive.ensure_chat(CHAT, "Ada").unwrap();
    worker
        .archive
        .insert_message(
            &crate::archive::tests::message(CHAT, "m1", 100, false),
            None,
        )
        .unwrap();

    let _clock = crate::util::fixed_clock::set(crate::util::fixed_clock::Clock {
        now: AT,
        zone: jiff::tz::TimeZone::UTC,
        twelve_hour: false,
    });
    for (index, duration) in crate::model::PinDuration::ALL.into_iter().enumerate() {
        worker.set_pin(CHAT.into(), "m1".into(), Some(duration));
        let command = inbox.try_recv().expect("MessagePinned command");
        let generation = (index + 1) as u64;
        match command {
            Command::MessagePinned {
                duration: got_duration,
                at,
                expires_at,
                generation: got_generation,
                ..
            } => {
                assert_eq!(got_duration, Some(duration));
                assert_eq!(at, AT);
                assert_eq!(expires_at, duration.expires_at(AT));
                assert_eq!(got_generation, generation);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        worker
            .handle_command(Command::MessagePinned {
                chat: CHAT.into(),
                message: "m1".into(),
                duration: Some(duration),
                at: AT + index as i64,
                generation,
                session: worker.stars.session,
                expires_at: duration.expires_at(AT),
                result: Ok(()),
            })
            .await;
        let pins = worker.archive.chat_pins(CHAT, AT).unwrap();
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].expires_at, duration.expires_at(AT));
        assert!(
            events.try_iter().any(|event| matches!(
                event,
                Event::PinChanged {
                    duration: Some(got),
                    ..
                } if got == duration
            )),
            "Event::PinChanged should carry {duration:?}"
        );
    }

    worker.set_pin(CHAT.into(), "m1".into(), None);
    assert!(matches!(
        inbox.try_recv(),
        Ok(Command::MessagePinned {
            duration: None,
            expires_at: 0,
            ..
        })
    ));
}

#[tokio::test]
async fn a_chat_removal_from_an_old_session_is_ignored() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let old = worker.account_session;
    worker.account_session = old.wrapping_add(1);
    // The new account has the same chat.
    worker.apply_history(history(CHAT, &[100, 200]), true);
    events.try_iter().for_each(drop);

    for done in [true, false] {
        worker
            .handle_command(Command::ChatDeleted {
                session: old,
                chat: CHAT.into(),
                deleted: done,
                through: 200,
            })
            .await;
        worker
            .handle_command(Command::ChatCleared {
                session: old,
                chat: CHAT.into(),
                cleared: done,
                through: 200,
            })
            .await;
    }

    assert!(worker.archive.chat(CHAT).expect("chat").is_some());
    assert_eq!(stored(&worker, CHAT), ["m100", "m200"]);
    assert_eq!(events.try_iter().count(), 0);
}
