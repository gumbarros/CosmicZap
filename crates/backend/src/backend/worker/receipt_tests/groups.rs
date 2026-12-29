//! Group metadata, notices and descriptions.

use super::*;

#[tokio::test]
async fn empty_group_metadata_preserves_titles_and_retries_with_backoff() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker
        .handle_command(Command::GroupInfo {
            chat: chat.into(),
            name: Some(String::new()),
            description: String::new(),
            description_generation: 0,
            request_generation: 0,
            participants: vec![PEER.into()],
            read_only: false,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            leave_generation: 0,
            info_locked: false,
            admin: false,
            subject_generation: 0,
            settings: Default::default(),
            settings_generation: 0,
        })
        .await;
    assert_eq!(
        worker.archive.chat(chat).unwrap().unwrap().name,
        "Weekend plans"
    );
    assert_eq!(worker.group_info.retry.len(), 1);
    worker.request_group_info(chat, false);
    assert!(
        worker.group_info.queue.is_empty(),
        "incoming traffic must respect backoff"
    );
    worker
        .handle_command(Command::GroupInfo {
            chat: chat.into(),
            name: Some("Current title".into()),
            description: String::new(),
            description_generation: 0,
            request_generation: 0,
            participants: vec![PEER.into()],
            read_only: false,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            leave_generation: 0,
            info_locked: false,
            admin: false,
            subject_generation: 0,
            settings: Default::default(),
            settings_generation: 0,
        })
        .await;
    assert_eq!(
        worker.archive.chat(chat).unwrap().unwrap().name,
        "Current title"
    );
    assert!(worker.group_info.retry.is_empty());
}

#[tokio::test]
async fn a_stale_metadata_snapshot_cannot_undo_a_leave() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker.own.pn = Some(ME.into());
    worker.archive.set_left(chat, true).unwrap();
    // The leave was confirmed after this request went out, so the answer
    // still lists us and must not resurrect the chat.
    worker.group_info.leave_generation.insert(chat.into(), 1);
    worker
        .handle_command(Command::GroupInfo {
            chat: chat.into(),
            name: Some("Weekend plans".into()),
            description: String::new(),
            description_generation: 0,
            request_generation: 0,
            participants: vec![PEER.into(), ME.into()],
            read_only: false,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            leave_generation: 0,
            info_locked: false,
            admin: false,
            subject_generation: 0,
            settings: Default::default(),
            settings_generation: 0,
        })
        .await;
    assert!(
        worker.archive.chat(chat).unwrap().unwrap().left,
        "the stale snapshot is ignored"
    );
    // A snapshot asked for after the leave is the phone's current word, so
    // it clears the leave when it lists us again.
    worker
        .handle_command(Command::GroupInfo {
            chat: chat.into(),
            name: Some("Weekend plans".into()),
            description: String::new(),
            description_generation: 0,
            request_generation: 0,
            participants: vec![PEER.into(), ME.into()],
            read_only: false,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            leave_generation: 1,
            info_locked: false,
            admin: false,
            subject_generation: 0,
            settings: Default::default(),
            settings_generation: 0,
        })
        .await;
    assert!(
        !worker.archive.chat(chat).unwrap().unwrap().left,
        "being listed again means we are back in"
    );
}

#[test]
fn cached_empty_subjects_are_recovered_and_permanent_failures_stop() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Group").unwrap();
    worker
        .archive
        .set_group_info(chat, Some("old"), &[PEER.into()], false)
        .unwrap();
    worker.archive.rename_chat(chat, "").unwrap();
    worker.request_group_info(chat, false);
    assert_eq!(worker.group_info.queue.pop_front().as_deref(), Some(chat));
    worker.handle_failed_group(chat.into(), true);
    worker.request_group_info(chat, false);
    assert!(worker.group_info.queue.is_empty());
}

/// The metadata says who may edit the group's info, and a group whose
/// archive predates that is asked once more even when its name and
/// members are known.
#[tokio::test]
async fn group_metadata_records_who_may_edit_its_info() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker
        .archive
        .set_group_info(chat, Some("Weekend plans"), &[PEER.into()], false)
        .unwrap();
    worker.request_group_info(chat, false);
    assert_eq!(
        worker.group_info.queue.pop_front().as_deref(),
        Some(chat),
        "the edit rights are not known yet"
    );
    worker.group_info.requested.clear();
    worker
        .handle_command(Command::GroupInfo {
            chat: chat.into(),
            name: Some("Weekend plans".into()),
            description: String::new(),
            description_generation: 0,
            request_generation: 0,
            participants: vec![PEER.into(), ME.into()],
            read_only: false,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            leave_generation: 0,
            info_locked: true,
            admin: true,
            subject_generation: 0,
            settings: Default::default(),
            settings_generation: 0,
        })
        .await;
    let row = worker.archive.chat(chat).unwrap().unwrap();
    assert_eq!(row.info_locked, Some(true));
    assert!(row.admin);
    assert!(row.can_edit_info());
    worker.request_group_info(chat, false);
    assert!(worker.group_info.queue.is_empty(), "nothing left to ask");
}

/// WhatsApp's lock and unlock notices change who may edit at once.
#[tokio::test]
async fn group_lock_notices_apply_before_the_refresh() {
    use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    worker.archive.ensure_chat(group, "Weekend plans").unwrap();
    worker
        .archive
        .set_group_rights(group, false, false)
        .unwrap();
    for (action, expected) in [
        (GroupNotificationAction::locked().build(), Some(true)),
        (GroupNotificationAction::Unlocked, Some(false)),
    ] {
        let update = wa_events::GroupUpdate::builder()
            .group_jid(group.parse().unwrap())
            .timestamp(whatsapp_rust::wacore::time::from_secs(100).unwrap())
            .addressing_mode(whatsapp_rust::types::message::AddressingMode::Pn)
            .action(Box::new(action))
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::GroupUpdate(update)))
            .await;
        assert_eq!(
            worker.archive.chat(group).unwrap().unwrap().info_locked,
            expected
        );
        assert_eq!(
            worker.group_info.queue.front().map(String::as_str),
            Some(group),
            "the metadata is refreshed too"
        );
    }
}

/// An admin removing us leaves the group as our own leave does, whether
/// the notice names us by our id, our phone number or our privacy id; a
/// notice removing someone else does not.
#[tokio::test]
async fn a_remove_notice_naming_us_leaves_the_group() {
    use whatsapp_rust::wacore::stanza::groups::{GroupNotificationAction, GroupParticipantInfo};
    let (mut worker, _events, _inbox, _wa) = worker();
    let our_lid = "15550009999@lid";
    worker.own.pn = Some(ME.into());
    worker.own.lid = Some(our_lid.into());
    let members = [PEER.to_owned(), ME.to_owned()];
    let member = |jid: &str, phone_number: Option<&str>, lid: Option<&str>| {
        let parse = |jid: &str| jid.parse().unwrap();
        GroupParticipantInfo::builder()
            .jid(parse(jid))
            .maybe_phone_number(phone_number.map(parse))
            .maybe_lid(lid.map(parse))
            .build()
    };
    let removed = |group: &str, participant: GroupParticipantInfo, at: i64| {
        wa_events::Event::GroupUpdate(
            wa_events::GroupUpdate::builder()
                .group_jid(group.parse().unwrap())
                .timestamp(whatsapp_rust::wacore::time::from_secs(at).unwrap())
                .addressing_mode(whatsapp_rust::types::message::AddressingMode::Pn)
                .action(Box::new(
                    GroupNotificationAction::remove()
                        .participants(vec![participant])
                        .build(),
                ))
                .build(),
        )
    };

    // Named by our id, by our phone number beside a privacy id, and by our
    // privacy id beside a phone number.
    for (group, us) in [
        ("123-654@g.us", member(ME, None, None)),
        ("123-655@g.us", member(PEER_LID, Some(ME), None)),
        ("123-656@g.us", member(PEER, None, Some(our_lid))),
    ] {
        worker.archive.ensure_chat(group, "Weekend plans").unwrap();
        worker
            .archive
            .set_group_info(group, None, &members, false)
            .unwrap();
        worker
            .handle_wa_event(Arc::new(removed(group, member(PEER, None, None), 100)))
            .await;
        assert!(!worker.archive.chat(group).unwrap().unwrap().left);
        worker
            .handle_wa_event(Arc::new(removed(group, us, 100)))
            .await;
        let chat = worker.archive.chat(group).unwrap().unwrap();
        assert!(chat.left, "{group}");
        assert!(chat.read_only, "{group}");
        assert_eq!(chat.participants, [PEER], "{group}");
    }
}

/// A group created on the phone gets a chat row before its first message.
#[tokio::test]
async fn created_group_notice_files_the_chat() {
    use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
    use whatsapp_rust::wacore_binary::Node;
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-789@g.us";
    assert!(worker.archive.chat(group).unwrap().is_none());
    let update = wa_events::GroupUpdate::builder()
        .group_jid(group.parse().unwrap())
        .timestamp(whatsapp_rust::wacore::time::from_secs(100).unwrap())
        .addressing_mode(whatsapp_rust::types::message::AddressingMode::Pn)
        .action(Box::new(
            GroupNotificationAction::create()
                .raw(Node::default())
                .build(),
        ))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::GroupUpdate(update)))
        .await;
    let chat = worker.archive.chat(group).unwrap().unwrap();
    assert_eq!(chat.last_activity, 100, "dated by the notice, not last");
    assert_eq!(
        worker.group_info.queue.front().map(String::as_str),
        Some(group)
    );
}

/// A create notice never brings back a group deleted after it, nor
/// moves an existing chat's activity back in time.
#[tokio::test]
async fn created_group_notice_respects_removal_and_newer_activity() {
    use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
    use whatsapp_rust::wacore_binary::Node;
    let notice = |group: &str, at: i64| {
        wa_events::Event::GroupUpdate(
            wa_events::GroupUpdate::builder()
                .group_jid(group.parse().unwrap())
                .timestamp(whatsapp_rust::wacore::time::from_secs(at).unwrap())
                .addressing_mode(whatsapp_rust::types::message::AddressingMode::Pn)
                .action(Box::new(
                    GroupNotificationAction::create()
                        .raw(Node::default())
                        .build(),
                ))
                .build(),
        )
    };
    let (mut worker, _events, _inbox, _wa) = worker();

    let deleted = "123-111@g.us";
    worker.archive.ensure_chat(deleted, "Deleted").unwrap();
    worker
        .archive
        .remove_chat_through(deleted, 200, true)
        .unwrap();
    assert!(worker.archive.chat(deleted).unwrap().is_none());
    worker.handle_wa_event(Arc::new(notice(deleted, 150))).await;
    assert!(
        worker.archive.chat(deleted).unwrap().is_none(),
        "a notice older than the deletion does not refile the chat"
    );

    let active = "123-222@g.us";
    worker.archive.ensure_chat(active, "Active").unwrap();
    worker.archive.touch_activity(active, 500).unwrap();
    worker.handle_wa_event(Arc::new(notice(active, 300))).await;
    assert_eq!(
        worker.archive.chat(active).unwrap().unwrap().last_activity,
        500,
        "an older notice never moves activity back"
    );
}

#[test]
fn old_groups_without_a_description_refresh_metadata() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "fixture@g.us";
    worker.archive.ensure_chat(group, "Fixture").unwrap();
    worker
        .archive
        .set_group_info(group, Some("Fixture"), &[PEER.into()], false)
        .unwrap();
    worker
        .archive
        .set_group_rights(group, false, false)
        .unwrap();
    worker.request_group_info(group, false);
    assert_eq!(
        worker.group_info.queue.front().map(String::as_str),
        Some(group)
    );
}

#[tokio::test]
async fn group_description_metadata_reaches_ui_without_repeated_queries() {
    let (mut worker, events, _inbox, _wa) = worker();
    let group = "fixture@g.us";
    worker.archive.ensure_chat(group, "Fixture").unwrap();
    for (description, expected) in [
        ("First line 🦀\nSecond line", "First line 🦀\nSecond line"),
        (" \n\t", ""),
    ] {
        worker
            .handle_command(Command::GroupInfo {
                chat: group.into(),
                name: Some("Fixture".into()),
                description: description.into(),
                description_generation: 0,
                request_generation: 0,
                participants: vec![PEER.into()],
                read_only: false,
                ephemeral_expiration: None,
                ephemeral_setting_timestamp: None,
                leave_generation: 0,
                info_locked: false,
                admin: false,
                subject_generation: 0,
                settings: Default::default(),
                settings_generation: 0,
            })
            .await;
        assert!(events.try_iter().any(|event| matches!(event,
                Event::ChatUpdated(row) if row.id == group && row.group_description.as_deref() == Some(expected)
            )));
        // A fresh worker's request set is empty too: the archive alone
        // must distinguish an absent description from an unknown one.
        worker.group_info.requested.clear();
        worker.request_group_info(group, false);
        assert!(worker.group_info.queue.is_empty());
    }
}

#[tokio::test]
async fn group_description_notices_change_and_remove_before_the_refresh() {
    use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
    let (mut worker, events, _inbox, _wa) = worker();
    let group = "fixture@g.us";
    for description in [
        Some("First description"),
        Some("Updated 🦀\nSecond line"),
        None,
    ] {
        let update = wa_events::GroupUpdate::builder()
            .group_jid(group.parse().unwrap())
            .timestamp(whatsapp_rust::wacore::time::from_secs(100).unwrap())
            .addressing_mode(whatsapp_rust::types::message::AddressingMode::Pn)
            .action(Box::new(
                GroupNotificationAction::description()
                    .id("fixture-description".into())
                    .maybe_description(description.map(str::to_owned))
                    .build(),
            ))
            .build();
        worker
            .handle_wa_event(Arc::new(wa_events::Event::GroupUpdate(update)))
            .await;
        let expected = description.unwrap_or_default();
        assert_eq!(
            worker
                .archive
                .chat(group)
                .unwrap()
                .unwrap()
                .group_description
                .as_deref(),
            Some(expected)
        );
        assert!(events.try_iter().any(|event| matches!(event,
            Event::ChatUpdated(row) if row.group_description.as_deref() == Some(expected)
        )));
        assert_eq!(
            worker.group_info.queue.front().map(String::as_str),
            Some(group)
        );
    }
}

#[tokio::test]
async fn group_description_notice_survives_an_earlier_metadata_answer() {
    use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "fixture@g.us";
    worker.archive.ensure_chat(group, "Fixture").unwrap();
    let update = wa_events::GroupUpdate::builder()
        .group_jid(group.parse().unwrap())
        .timestamp(whatsapp_rust::wacore::time::from_secs(100).unwrap())
        .addressing_mode(whatsapp_rust::types::message::AddressingMode::Pn)
        .action(Box::new(
            GroupNotificationAction::description()
                .id("fixture-description".into())
                .maybe_description(Some("New description".into()))
                .build(),
        ))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::GroupUpdate(update)))
        .await;
    worker
        .handle_command(Command::GroupInfo {
            chat: group.into(),
            name: Some("Fixture".into()),
            description: "Old description".into(),
            description_generation: 0,
            request_generation: worker
                .group_info
                .generation
                .get(group)
                .copied()
                .unwrap_or(0),
            participants: vec![PEER.into()],
            read_only: false,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            leave_generation: 0,
            info_locked: false,
            admin: false,
            subject_generation: 0,
            settings: Default::default(),
            settings_generation: 0,
        })
        .await;
    assert_eq!(
        worker
            .archive
            .chat(group)
            .unwrap()
            .unwrap()
            .group_description
            .as_deref(),
        Some("New description")
    );
}

#[tokio::test]
async fn group_description_cache_survives_failed_metadata_refreshes() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "fixture@g.us";
    worker.archive.ensure_chat(group, "Fixture").unwrap();
    worker
        .archive
        .set_group_description(group, "Cached description")
        .unwrap();
    worker
        .handle_command(Command::GroupInfoFailed {
            chat: group.into(),
            permanent: false,
            request_generation: 0,
        })
        .await;
    assert_eq!(
        worker
            .archive
            .chat(group)
            .unwrap()
            .unwrap()
            .group_description
            .as_deref(),
        Some("Cached description")
    );
    assert_eq!(worker.group_info.retry.len(), 1);
}

#[tokio::test]
async fn superseded_group_metadata_replies_cannot_overwrite_description() {
    for newer_first in [true, false] {
        let (mut worker, events, _inbox, _wa) = worker();
        let group = "fixture@g.us";
        worker.archive.ensure_chat(group, "Fixture").unwrap();
        worker
            .archive
            .set_group_description(group, "Cached description")
            .unwrap();
        let snapshot = |request_generation, description: &str| Command::GroupInfo {
            chat: group.into(),
            request_generation,
            name: Some("Fixture".into()),
            description: description.into(),
            description_generation: 0,
            participants: vec![PEER.into()],
            read_only: false,
            ephemeral_expiration: None,
            ephemeral_setting_timestamp: None,
            leave_generation: 0,
            info_locked: false,
            admin: false,
            subject_generation: 0,
            settings: Default::default(),
            settings_generation: 0,
        };
        worker.request_group_info(group, true);
        let older = snapshot(
            worker
                .group_info
                .generation
                .get(group)
                .copied()
                .unwrap_or(0),
            "Old description",
        );
        worker.request_group_info(group, true);
        let newer = snapshot(
            worker
                .group_info
                .generation
                .get(group)
                .copied()
                .unwrap_or(0),
            "New description",
        );
        if newer_first {
            worker.handle_command(newer).await;
            events.try_iter().for_each(drop);
            worker.handle_command(older).await;
        } else {
            worker.handle_command(older).await;
            assert_eq!(
                worker
                    .archive
                    .chat(group)
                    .unwrap()
                    .unwrap()
                    .group_description
                    .as_deref(),
                Some("Cached description")
            );
            assert!(
                events.try_iter().next().is_none(),
                "a superseded reply must not reach the UI"
            );
            worker.handle_command(newer).await;
        }
        assert_eq!(
            worker
                .archive
                .chat(group)
                .unwrap()
                .unwrap()
                .group_description
                .as_deref(),
            Some("New description")
        );
        if newer_first {
            assert!(
                events.try_iter().next().is_none(),
                "a superseded reply must not reach the UI"
            );
        } else {
            assert!(events.try_iter().any(|event| matches!(event,
                    Event::ChatUpdated(row) if row.group_description.as_deref() == Some("New description")
                )));
        }
    }
}

#[tokio::test]
async fn superseded_group_metadata_failures_cannot_reset_the_new_request() {
    for permanent in [false, true] {
        let (mut worker, _events, _inbox, _wa) = worker();
        let group = "fixture@g.us";
        worker.request_group_info(group, true);
        let older = worker
            .group_info
            .generation
            .get(group)
            .copied()
            .unwrap_or(0);
        worker.request_group_info(group, true);
        let newer = worker
            .group_info
            .generation
            .get(group)
            .copied()
            .unwrap_or(0);
        worker
            .handle_command(Command::GroupInfoFailed {
                chat: group.into(),
                request_generation: older,
                permanent,
            })
            .await;
        assert!(worker.group_info.requested.contains(group));
        assert!(
            worker.group_info.retry.is_empty(),
            "only the current operation may schedule a retry"
        );
        assert!(!worker.group_info.tries.contains_key(group));
        worker
            .handle_command(Command::GroupInfoFailed {
                chat: group.into(),
                request_generation: newer,
                permanent: false,
            })
            .await;
        assert_eq!(worker.group_info.retry.len(), 1);
    }
}
/// A renamed community, or a renamed group of one, tells the window at
/// once: the community has no chat of its own whose update would.
#[tokio::test]
async fn a_rename_reaches_the_communities_page() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.archive.ensure_chat("sub@g.us", "Old group").unwrap();
    worker
        .archive
        .save_communities(&[(
            crate::model::CommunityInfo {
                id: "comm@g.us".into(),
                name: "Old community".into(),
                description: None,
                participant_count: None,
                subgroups: vec![crate::model::CommunitySubgroup {
                    id: "sub@g.us".into(),
                    name: "Old group".into(),
                    participant_count: None,
                    is_default_sub_group: false,
                    is_general_chat: false,
                    is_hidden_group: false,
                }],
            },
            true,
        )])
        .unwrap();
    let metadata = |chat: &str, name: &str| Command::GroupInfo {
        chat: chat.into(),
        name: Some(name.into()),
        description: String::new(),
        description_generation: 0,
        request_generation: 0,
        participants: vec![PEER.into(), ME.into()],
        read_only: false,
        ephemeral_expiration: None,
        ephemeral_setting_timestamp: None,
        leave_generation: 0,
        info_locked: false,
        admin: false,
        subject_generation: 0,
        settings: Default::default(),
        settings_generation: 0,
    };
    let shown = || {
        events
            .try_iter()
            .filter_map(|event| match event {
                Event::Communities(list) => {
                    Some((list[0].name.clone(), list[0].subgroups[0].name.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    worker
        .handle_command(metadata("comm@g.us", "New community"))
        .await;
    assert_eq!(shown(), [("New community".into(), "Old group".into())]);
    worker
        .handle_command(metadata("sub@g.us", "Renamed on the phone"))
        .await;
    assert_eq!(
        shown(),
        [("New community".into(), "Renamed on the phone".into())]
    );
    worker
        .handle_command(metadata("sub@g.us", "Renamed on the phone"))
        .await;
    assert_eq!(shown(), [], "the same subject again is no news");
    worker
        .handle_command(Command::GroupEdited {
            chat: "sub@g.us".into(),
            edit: GroupEdit::Name("Renamed here".into()),
            session: 0,
            result: Ok(()),
        })
        .await;
    assert_eq!(shown(), [("New community".into(), "Renamed here".into())]);
}
