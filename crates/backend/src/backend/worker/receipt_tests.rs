
pub(super) use super::fixture::worker;
use super::*;
use crate::model::{Content, Delivery, Message};

const ME: &str = "15550001111@s.whatsapp.net";
pub(super) const PEER: &str = "4917663430455@s.whatsapp.net";
const PEER_LID: &str = "167650256810092@lid";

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
    assert_eq!(worker.group_info_retry.len(), 1);
    worker.request_group_info(chat, false);
    assert!(
        worker.group_info_queue.is_empty(),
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
    assert!(worker.group_info_retry.is_empty());
}

#[tokio::test]
async fn a_stale_metadata_snapshot_cannot_undo_a_leave() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker.me_pn = Some(ME.into());
    worker.archive.set_left(chat, true).unwrap();
    // The leave was confirmed after this request went out, so the answer
    // still lists us and must not resurrect the chat.
    worker.leave_generation.insert(chat.into(), 1);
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
    assert_eq!(worker.group_info_queue.pop_front().as_deref(), Some(chat));
    worker.handle_failed_group(chat.into(), true);
    worker.request_group_info(chat, false);
    assert!(worker.group_info_queue.is_empty());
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
        worker.group_info_queue.pop_front().as_deref(),
        Some(chat),
        "the edit rights are not known yet"
    );
    worker.group_info_requested.clear();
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
    assert!(worker.group_info_queue.is_empty(), "nothing left to ask");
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
            .is_lid_addressing_mode(false)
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
            worker.group_info_queue.front().map(String::as_str),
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
    worker.me_pn = Some(ME.into());
    worker.me_lid = Some(our_lid.into());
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
                .is_lid_addressing_mode(false)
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
        .is_lid_addressing_mode(false)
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
        worker.group_info_queue.front().map(String::as_str),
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
                .is_lid_addressing_mode(false)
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
        worker.group_info_queue.front().map(String::as_str),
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
        worker.group_info_requested.clear();
        worker.request_group_info(group, false);
        assert!(worker.group_info_queue.is_empty());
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
            .is_lid_addressing_mode(false)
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
            worker.group_info_queue.front().map(String::as_str),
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
        .is_lid_addressing_mode(false)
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
                .group_info_generation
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
    assert_eq!(worker.group_info_retry.len(), 1);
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
                .group_info_generation
                .get(group)
                .copied()
                .unwrap_or(0),
            "Old description",
        );
        worker.request_group_info(group, true);
        let newer = snapshot(
            worker
                .group_info_generation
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
            .group_info_generation
            .get(group)
            .copied()
            .unwrap_or(0);
        worker.request_group_info(group, true);
        let newer = worker
            .group_info_generation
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
        assert!(worker.group_info_requested.contains(group));
        assert!(
            worker.group_info_retry.is_empty(),
            "only the current operation may schedule a retry"
        );
        assert!(!worker.group_info_tries.contains_key(group));
        worker
            .handle_command(Command::GroupInfoFailed {
                chat: group.into(),
                request_generation: newer,
                permanent: false,
            })
            .await;
        assert_eq!(worker.group_info_retry.len(), 1);
    }
}

fn errors(events: &std::sync::mpsc::Receiver<Event>) -> Vec<String> {
    events
        .try_iter()
        .filter_map(|event| match event {
            Event::Error(message) => Some(message),
            Event::GroupSaving { .. } | Event::TimerSaving { .. } => Some("saving".into()),
            _ => None,
        })
        .collect()
}

/// A rename or photo change goes out only when we may make it, with a
/// name WhatsApp accepts; empty or unchanged names do nothing at all.
#[tokio::test]
async fn a_group_description_is_filed_once_whatsapp_accepts_it() {
    let (mut worker, events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker.archive.set_group_rights(chat, false, false).unwrap();
    worker.archive.set_group_description(chat, "Old").unwrap();
    let edit = |description: &str| Command::SetGroupDescription {
        chat: chat.into(),
        description: description.into(),
    };
    // The same text asks nothing of WhatsApp.
    worker.handle_command(edit(" Old ")).await;
    assert!(errors(&events).is_empty());
    worker
        .handle_command(edit(&"x".repeat(crate::model::GROUP_DESCRIPTION_LIMIT + 1)))
        .await;
    assert_eq!(errors(&events).len(), 1, "too long");
    let generation = |worker: &Worker| worker.description_generation.get(chat).copied();
    let stored = |worker: &Worker| {
        worker
            .archive
            .chat(chat)
            .unwrap()
            .unwrap()
            .group_description
    };
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Description("New".into()),
            session: worker.account_session,
            result: Err("refused".into()),
        })
        .await;
    assert_eq!(stored(&worker).as_deref(), Some("Old"));
    assert_eq!(generation(&worker), None);
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Description("New".into()),
            session: worker.account_session,
            result: Ok(()),
        })
        .await;
    assert_eq!(stored(&worker).as_deref(), Some("New"));
    assert_eq!(
        generation(&worker),
        Some(1),
        "older metadata cannot undo it"
    );
}

#[tokio::test]
async fn group_edits_check_the_rights_and_the_name_first() {
    let (mut worker, events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker.archive.set_group_rights(chat, true, false).unwrap();
    for name in ["", "   ", "Weekend plans", " Weekend plans "] {
        worker
            .handle_command(Command::SetGroupName {
                chat: chat.into(),
                name: name.into(),
            })
            .await;
    }
    assert!(errors(&events).is_empty(), "nothing to change");

    let rename = |name: &str| Command::SetGroupName {
        chat: chat.into(),
        name: name.into(),
    };
    worker.handle_command(rename("Trip")).await;
    worker
        .handle_command(Command::SetGroupPicture {
            chat: chat.into(),
            jpeg: None,
        })
        .await;
    assert_eq!(
        errors(&events),
        vec!["Only admins can change this group's name and photo.".to_owned(); 2],
        "a locked group is for admins"
    );

    worker.archive.set_group_rights(chat, true, true).unwrap();
    worker
        .handle_command(rename(&"x".repeat(crate::model::GROUP_NAME_LIMIT + 1)))
        .await;
    worker
        .handle_command(rename(&"é".repeat(crate::model::GROUP_NAME_LIMIT)))
        .await;
    let said = errors(&events);
    assert!(said[0].contains("at most 100 characters"), "{said:?}");
    // The longest name passes and only the missing link stops it.
    assert!(said[1].starts_with("Connect to WhatsApp"), "{said:?}");
    assert_eq!(said.len(), 2, "nothing was sent: {said:?}");
    assert_eq!(
        worker.archive.chat(chat).unwrap().unwrap().name,
        "Weekend plans"
    );
}

/// The new name lands once WhatsApp accepts it, and metadata asked for
/// before that cannot bring the old name back; a later snapshot still
/// carries renames made on the phone.
#[tokio::test]
async fn an_accepted_rename_outlives_a_stale_metadata_snapshot() {
    let (mut worker, events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker.archive.set_group_rights(chat, false, false).unwrap();
    let snapshot = |name: &str, subject_generation| Command::GroupInfo {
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
        subject_generation,
        settings: Default::default(),
        settings_generation: 0,
    };
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Name("Trip".into()),
            session: 0,
            result: Ok(()),
        })
        .await;
    let said: Vec<_> = events.try_iter().collect();
    assert!(said.iter().any(|event| matches!(event,
            Event::ChatUpdated(row) if row.name == "Trip")));
    assert!(
        said.iter()
            .any(|event| matches!(event, Event::GroupSaving { saving: false, .. }))
    );
    worker.handle_command(snapshot("Weekend plans", 0)).await;
    assert_eq!(worker.archive.chat(chat).unwrap().unwrap().name, "Trip");
    worker
        .handle_command(snapshot("Renamed on the phone", 1))
        .await;
    assert_eq!(
        worker.archive.chat(chat).unwrap().unwrap().name,
        "Renamed on the phone"
    );
}

/// A refused change keeps the old name, says why, and asks WhatsApp who
/// may edit now; any other failure says what did not happen.
#[tokio::test]
async fn a_refused_group_edit_keeps_the_old_value_and_relearns_the_rights() {
    let (mut worker, events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker.archive.ensure_chat(chat, "Weekend plans").unwrap();
    worker.archive.set_group_rights(chat, false, false).unwrap();
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Name("Trip".into()),
            session: 0,
            result: Err("received a server error response: code=403, text='forbidden'".into()),
        })
        .await;
    assert_eq!(
        errors(&events),
        vec![
            "saving".to_owned(),
            "Only admins can change this group's name and photo.".to_owned()
        ]
    );
    assert_eq!(
        worker.archive.chat(chat).unwrap().unwrap().name,
        "Weekend plans"
    );
    assert_eq!(
        worker.group_info_queue.front().map(String::as_str),
        Some(chat)
    );

    // A refused timer names the timer, not the group's name and photo,
    // and relearns the rights the same way.
    worker.group_info_queue.clear();
    worker.group_info_requested.clear();
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Timer(604_800),
            session: 0,
            result: Err("received a server error response: code=403, text='forbidden'".into()),
        })
        .await;
    assert_eq!(
        errors(&events),
        vec![
            "saving".to_owned(),
            "Only admins can change disappearing messages.".to_owned()
        ]
    );
    assert_eq!(
        worker.group_info_queue.front().map(String::as_str),
        Some(chat)
    );

    worker.group_info_queue.clear();
    worker.group_info_requested.clear();
    for (edit, said) in [
        (
            GroupEdit::Name("Trip".into()),
            "Could not rename the group.",
        ),
        (
            GroupEdit::Picture { removed: false },
            "Could not change the group's photo.",
        ),
        (
            GroupEdit::Picture { removed: true },
            "Could not remove the group's photo.",
        ),
        (
            GroupEdit::Timer(604_800),
            "Could not change disappearing messages.",
        ),
    ] {
        worker
            .handle_command(Command::GroupEdited {
                chat: chat.into(),
                edit,
                session: 0,
                result: Err("IQ request timed out".into()),
            })
            .await;
        assert_eq!(errors(&events), vec!["saving".to_owned(), said.to_owned()]);
    }
    assert!(
        worker.group_info_queue.is_empty(),
        "the rights were not the problem"
    );
}

/// A removed group photo clears both cached sizes at once.
#[tokio::test]
async fn a_removed_group_photo_clears_the_pictures() {
    let (mut worker, events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Picture { removed: true },
            session: 0,
            result: Ok(()),
        })
        .await;
    let cleared: Vec<bool> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Avatar {
                id,
                full,
                path: None,
                ..
            } if id == chat => Some(full),
            _ => None,
        })
        .collect();
    assert_eq!(cleared, vec![false, true]);
}

/// A photo WhatsApp accepted from us shows in both sizes from the bytes
/// we sent, at once, without a lookup the server may still answer with
/// the old picture. One it refused is forgotten.
#[tokio::test]
async fn an_accepted_group_photo_shows_what_was_sent() {
    let (mut worker, events, _inbox, _wa) = worker();
    let chat = "fixture@g.us";
    let jpeg = b"\xff\xd8 new photo".to_vec();
    worker.group_pictures_sent.insert(chat.into(), jpeg.clone());
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Picture { removed: false },
            session: 0,
            result: Ok(()),
        })
        .await;
    let shown: Vec<(bool, PathBuf)> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Avatar {
                id,
                full,
                path: Some(path),
                changed: true,
            } if id == chat => Some((full, path)),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown.iter().map(|(full, _)| *full).collect::<Vec<_>>(),
        vec![false, true]
    );
    for (_, path) in &shown {
        assert_eq!(std::fs::read(path).unwrap(), jpeg);
    }
    assert!(worker.group_pictures_sent.is_empty());

    worker.group_pictures_sent.insert(chat.into(), jpeg.clone());
    worker
        .handle_command(Command::GroupEdited {
            chat: chat.into(),
            edit: GroupEdit::Picture { removed: false },
            session: 0,
            result: Err("IQ request timed out".into()),
        })
        .await;
    assert!(worker.group_pictures_sent.is_empty());
}

#[test]
fn refused_group_edits_are_told_from_failures() {
    assert!(group_edit_refused(
        "received a server error response: code=403, text='forbidden'"
    ));
    assert!(group_edit_refused(
        "received a server error response: code=401, text='not-authorized'"
    ));
    assert!(!group_edit_refused("IQ request timed out"));
    assert!(!group_edit_refused(
        "received a server error response: code=500, text='internal-server-error'"
    ));
}

/// Pictures are cropped to their centred square and scaled down to the
/// size WhatsApp uses; smaller ones keep their size.
#[test]
fn group_photos_are_centre_cropped_squares_of_at_most_640_pixels() {
    let wide = image::RgbImage::from_fn(1600, 1000, |x, _| {
        // The centre is green, the sides that the crop drops are red.
        if (300..1300).contains(&x) {
            image::Rgb([0, 200, 0])
        } else {
            image::Rgb([200, 0, 0])
        }
    });
    let jpeg = square_picture_jpeg(&image::DynamicImage::ImageRgb8(wide)).unwrap();
    let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
        .unwrap()
        .to_rgb8();
    assert_eq!(decoded.dimensions(), (640, 640));
    for x in [2, 320, 637] {
        let pixel = decoded.get_pixel(x, 320);
        assert!(
            pixel[1] > 150 && pixel[0] < 60,
            "only the centre is kept: {pixel:?}"
        );
    }
    let small = image::DynamicImage::ImageRgb8(image::RgbImage::new(300, 200));
    let jpeg = square_picture_jpeg(&small).unwrap();
    let decoded = image::load_from_memory(&jpeg).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (200, 200));
}

/// Creates a test worker with an in-memory archive and open channels.
#[test]
fn group_questions_wait_in_line() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker
        .archive
        .ensure_chat("1-1@g.us", "Group")
        .expect("chat");
    worker
        .archive
        .ensure_chat("2-2@g.us", "Group")
        .expect("chat");
    worker.request_group_info("1-1@g.us", false);
    worker.request_group_info("2-2@g.us", false);
    worker.request_group_info("1-1@g.us", false);
    assert_eq!(worker.group_info_queue.len(), 2, "asked once each");
    // Forced requests go to the front.
    worker.request_group_info("1-1@g.us", true);
    assert_eq!(
        worker.group_info_queue.front().map(String::as_str),
        Some("1-1@g.us")
    );
    // Without a client, processing schedules a retry.
    worker.pump_group_info();
    assert!(worker.group_info_queue.is_empty() || worker.group_info_retry.len() >= 2);
    // Permanent failures are not requeued.
    worker.group_info_retry.clear();
    worker.handle_failed_group("gone@g.us".to_owned(), true);
    assert!(worker.group_info_retry.is_empty());
    // Retry transient failures after their delay.
    worker.handle_failed_group("busy@g.us".to_owned(), false);
    assert_eq!(worker.group_info_retry.len(), 1);
    assert_eq!(worker.group_info_tries.get("busy@g.us"), Some(&1));
}

#[test]
fn a_serial_forward_starts_the_next_job_on_the_running_one_ack() {
    let mut queue = ForwardQueue::new();
    assert!(queue.push(Vec::new()).is_none());

    let first = queue.push(vec![("only".into(), 7)]).expect("first job");
    assert_eq!(first, ("only".to_owned(), 7));
    assert!(matches!(queue.ack("only"), ForwardStep::Finished));
    assert!(queue.current.is_none());

    let first = queue
        .push(vec![("a".into(), 1), ("b".into(), 2), ("c".into(), 3)])
        .expect("first job");
    assert_eq!(first, ("a".to_owned(), 1));
    // A second batch waits behind the running one, in order.
    assert!(queue.push(vec![("d".into(), 4)]).is_none());
    assert!(matches!(queue.ack("other"), ForwardStep::Ignore));
    assert_eq!(queue.current.as_deref(), Some("a"));

    let ForwardStep::Next { id, payload } = queue.ack("a") else {
        panic!("the running job's ack starts the next one");
    };
    assert_eq!((id.as_str(), payload), ("b", 2));
    // A failed send reports the same ack; a stall would leave current as b.
    let ForwardStep::Next { id, payload } = queue.ack("b") else {
        panic!("a failed send still starts the next job");
    };
    assert_eq!((id.as_str(), payload), ("c", 3));
    let ForwardStep::Next { id, payload } = queue.ack("c") else {
        panic!("the batch queued behind it follows");
    };
    assert_eq!((id.as_str(), payload), ("d", 4));
    assert!(matches!(queue.ack("d"), ForwardStep::Finished));
    assert!(queue.current.is_none());
    assert!(queue.remaining.is_empty());
}

/// A locked chat takes what is written in it, but never a forward.
#[test]
fn locked_chats_accept_sends_but_not_forwards() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.privacy_ready = true;
    worker
        .archive
        .upsert_chat(&Chat::new(PEER.to_owned(), "Fixture".to_owned()))
        .unwrap();
    worker.archive.set_locked(PEER, true).unwrap();
    assert!(worker.destination_writable(PEER));
    assert!(!worker.forward_writable(PEER));
}

/// A later lock, departure, or privacy reset prevents a queued send and
/// leaves an explicit failure, without blocking other authorized recipients.
#[test]
fn queued_forwards_recheck_destination_authority_before_starting() {
    for unavailable in ["locked", "left", "read-only", "privacy"] {
        let (mut worker, _events, _inbox, _wa) = worker();
        worker.privacy_ready = true;
        let chat = Chat::new(PEER.to_owned(), "Fixture".to_owned());
        worker.archive.upsert_chat(&chat).unwrap();
        let mut queue = ForwardQueue::new();
        let payload = || (PEER.to_owned(), Jid::pn(PEER), wa::Message::default(), None);
        queue
            .push(vec![
                ("running".to_owned(), payload()),
                ("queued".to_owned(), payload()),
            ])
            .unwrap();
        worker.forward_queue = Some(queue);
        worker.store_message(
            Message {
                status: Delivery::Pending,
                ..own_message("queued", 1)
            },
            None,
            None,
        );
        match unavailable {
            "locked" => worker.archive.set_locked(PEER, true).unwrap(),
            "left" => worker.archive.set_left(PEER, true).unwrap(),
            "read-only" => worker
                .archive
                .set_group_info(PEER, None, &[], true)
                .unwrap(),
            _ => worker.privacy_ready = false,
        }
        assert!(
            worker.next_writable_forward("running").is_none(),
            "{unavailable}"
        );
        assert!(worker.forward_queue.is_none());
        assert_eq!(
            worker
                .archive
                .message(PEER, "queued")
                .unwrap()
                .unwrap()
                .status,
            Delivery::Failed
        );
    }
    let (mut worker, events, _inbox, _wa) = worker();
    worker.privacy_ready = true;
    let mut queue = ForwardQueue::new();
    let blocked = "blocked@s.whatsapp.net".to_owned();
    let chat = Chat::new(blocked.clone(), "Fixture".to_owned());
    worker.archive.upsert_chat(&chat).unwrap();
    worker.archive.set_locked(&blocked, true).unwrap();
    queue
        .push(vec![
            (
                "running".to_owned(),
                (PEER.to_owned(), Jid::pn(PEER), wa::Message::default(), None),
            ),
            (
                "blocked".to_owned(),
                (
                    blocked.clone(),
                    Jid::pn(&blocked),
                    wa::Message::default(),
                    None,
                ),
            ),
            (
                "blocked-second".to_owned(),
                (
                    blocked.clone(),
                    Jid::pn(&blocked),
                    wa::Message::default(),
                    None,
                ),
            ),
            (
                "allowed".to_owned(),
                (PEER.to_owned(), Jid::pn(PEER), wa::Message::default(), None),
            ),
        ])
        .unwrap();
    worker.forward_queue = Some(queue);
    let (id, job) = worker
        .next_writable_forward("running")
        .expect("the next authorized recipient");
    assert_eq!(id, "allowed");
    assert_eq!(job.0, PEER);
    let errors = std::iter::from_fn(|| events.try_recv().ok())
            .filter(|event| matches!(event, Event::Error(reason) if reason == "This conversation is read-only in CosmicZap"))
            .count();
    assert_eq!(errors, 1, "skipped jobs report one error per advance");
    assert_eq!(
        worker.forward_queue.as_ref().unwrap().current.as_deref(),
        Some("allowed")
    );
}

/// Stores a text whose raw protobuf carries `score`, or none at all.
fn store_forwarded(worker: &Worker, id: &str, score: Option<u32>) {
    let raw = score.map(|score| {
        let mut context = wa::ContextInfo::default();
        context.is_forwarded = Some(true);
        context.forwarding_score = Some(score);
        wa::Message::text_with_context("Forwarded fixture", context).encode_to_vec()
    });
    worker
        .archive
        .insert_message(&own_message(id, 1), raw.as_deref())
        .unwrap();
}

/// WhatsApp lets a message forwarded many times go to one chat at a time,
/// judged from the score in the archived protobuf.
#[test]
fn the_forwarding_limit_follows_the_forwarding_score() {
    let (worker, _events, _inbox, _wa) = worker();
    store_forwarded(&worker, "plain", None);
    store_forwarded(&worker, "twice", Some(4));
    store_forwarded(&worker, "many", Some(5));
    store_forwarded(&worker, "sentinel", Some(127));
    let limit = |ids: &[&str]| {
        worker.forward_limit(
            PEER,
            &ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(limit(&["plain"]), 5);
    assert_eq!(limit(&["twice"]), 5);
    assert_eq!(limit(&["missing"]), 5);
    assert_eq!(limit(&["many"]), 1);
    assert_eq!(limit(&["sentinel"]), 1);
    assert_eq!(
        limit(&["plain", "sentinel"]),
        1,
        "one such message is enough"
    );
}

#[tokio::test]
async fn a_batch_over_the_forwarding_limit_is_refused_whole() {
    for (score, recipients) in [(Some(127), 2), (None, 6)] {
        let (mut worker, events, _inbox, _wa) = worker();
        worker.privacy_ready = true;
        store_forwarded(&worker, "source", score);
        let to_chats: Vec<ChatId> = (0..recipients)
            .map(|index| format!("1555000{index:04}@s.whatsapp.net"))
            .collect();
        worker
            .handle_command(Command::Forward {
                from_chat: PEER.into(),
                messages: vec!["source".into()],
                to_chats: to_chats.clone(),
            })
            .await;
        let errors: Vec<String> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::Error(error) => Some(error),
                _ => None,
            })
            .collect();
        let expected = if score.is_some() {
            "Messages forwarded many times can be forwarded to only one chat"
        } else {
            "Messages can be forwarded to up to 5 chats at once"
        };
        assert_eq!(errors, [expected]);
        for chat in &to_chats {
            assert!(worker.archive.messages(chat, None, 10).unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn the_forwarding_limit_is_answered_for_the_dialog() {
    let (mut worker, events, _inbox, _wa) = worker();
    store_forwarded(&worker, "many", Some(127));
    worker
        .handle_command(Command::ForwardLimit {
            from_chat: PEER.into(),
            messages: vec!["many".into()],
        })
        .await;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::ForwardLimit { from_chat, messages, limit: 1 }
            if from_chat == PEER && messages == ["many"]
    )));
}

/// A batch belongs to the session that was sending it. The proxy-change
/// reconnect stops the bot and starts another, and every send is its own
/// task, so one can report its tick after the stop, inside the window the
/// connection teardown waits for. Dropping the queue with the session is
/// what keeps that tick from resuming the batch through the one after it.
#[tokio::test]
async fn stopping_the_bot_drops_a_running_forward_batch() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let to_chat = PEER.to_owned();
    let jid = Jid::pn(PEER);
    let mut queue = ForwardQueue::new();
    let running = queue
        .push(vec![
            (
                "a".to_owned(),
                (to_chat.clone(), jid.clone(), wa::Message::default(), None),
            ),
            (
                "b".to_owned(),
                (to_chat.clone(), jid.clone(), wa::Message::default(), None),
            ),
        ])
        .expect("the first job of the batch");
    assert_eq!(running.0, "a");
    worker.forward_queue = Some(queue);
    for id in ["a", "b"] {
        let pending = Message {
            status: Delivery::Pending,
            ..own_message(id, 1)
        };
        worker.store_message(pending, None, None);
    }

    worker.stop_bot().await;

    // Nothing resends a pending message, so the one that never started is
    // failed, visibly; the running one still reports for itself.
    let status = |worker: &Worker, id| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("stored")
            .status
    };
    assert_eq!(status(&worker, "b"), Delivery::Failed);
    assert_eq!(status(&worker, "a"), Delivery::Pending);

    assert!(
        worker.forward_queue.is_none(),
        "the batch goes with the session that was sending it"
    );
    // The stale tick therefore has nothing to advance, whichever job it
    // names: the queue it belonged to is gone.
    worker.advance_serial_forward("a");
    assert!(worker.forward_queue.is_none());
}

/// View-once photos filed as attachments before they were recognised
/// become the placeholder; ordinary photos and any file already on disk
/// stay as they are.
#[test]
fn archived_view_once_media_becomes_the_placeholder() {
    let (mut worker, _events, _commands, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Demo").unwrap();
    let image = |view_once| {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.mimetype = Some("image/jpeg".into());
            proto.view_once = view_once;
            proto
        });
        proto
    };
    let once = image(Some(true));
    let plain = image(None);
    for (id, raw, path) in [
        ("once", &once, None),
        ("once-on-disk", &once, Some("/fixture/once.jpg")),
        ("plain", &plain, None),
    ] {
        let mut message = own_message(id, 1);
        let Some(Content::Image {
            mut media, caption, ..
        }) = classify_base(raw.base_message())
        else {
            panic!("not an image");
        };
        media.path = path.map(std::path::PathBuf::from);
        // Filed as an ordinary photo, before view once was recognised.
        message.content = Content::Image {
            caption,
            media,
            motion: None,
        };
        worker
            .archive
            .insert_message(&message, Some(&raw.encode_to_vec()))
            .unwrap();
    }
    worker.backfill_view_once();
    let stored = |id: &str| worker.archive.message(PEER, id).unwrap().unwrap().content;
    assert_eq!(
        stored("once"),
        Content::PhoneOnly {
            view_once: true,
            live_location: false,
            once: Some(crate::model::OnceMedia::Photo),
        }
    );
    assert!(matches!(stored("once-on-disk"), Content::Image { .. }));
    assert!(matches!(stored("plain"), Content::Image { .. }));
    assert_eq!(
        worker.archive.meta("view_once_media").unwrap().as_deref(),
        Some("1")
    );
}

#[test]
fn archived_round_videos_become_notes_and_keep_their_rows() {
    let (mut worker, _events, _commands, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Demo").unwrap();
    let clip = {
        let mut proto = wa::message::VideoMessage::default();
        proto.mimetype = Some("video/mp4".into());
        proto
    };
    let round = {
        let mut proto = wa::Message::default();
        proto.ptv_message = MessageField::some(clip.clone());
        proto
    };
    let plain = {
        let mut proto = wa::Message::default();
        proto.video_message = MessageField::some(clip);
        proto
    };
    for (id, raw) in [("round", &round), ("plain", &plain)] {
        let mut message = own_message(id, 1);
        let Some(Content::Video {
            mut media,
            seconds,
            gif,
            ..
        }) = classify(raw)
        else {
            panic!("not a video");
        };
        media.path = Some(std::path::PathBuf::from("/fixture/clip.mp4"));
        // Filed before round videos were told apart.
        message.content = Content::Video {
            caption: None,
            media,
            seconds,
            gif,
            note: false,
        };
        worker
            .archive
            .insert_message(&message, Some(&raw.encode_to_vec()))
            .unwrap();
    }
    worker.backfill_video_notes();
    let stored = |id: &str| worker.archive.message(PEER, id).unwrap().unwrap().content;
    match stored("round") {
        Content::Video { note, media, .. } => {
            assert!(note);
            assert_eq!(
                media.path,
                Some(std::path::PathBuf::from("/fixture/clip.mp4"))
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        stored("plain"),
        Content::Video { note: false, .. }
    ));
    assert_eq!(
        worker.archive.meta("video_notes").unwrap().as_deref(),
        Some("1")
    );
}

pub(super) fn own_message(id: &str, timestamp: i64) -> Message {
    Message {
        id: id.into(),
        chat: PEER.into(),
        sender: ME.into(),
        sender_name: None,
        from_me: true,
        timestamp,
        content: Content::text("hi"),
        status: Delivery::Sent,
        delivered_at: None,
        read_at: None,
        quoted: None,
        reactions: Vec::new(),
        history_order: None,
        edited: false,
        mentions: Vec::new(),
        forwarded: false,
        thumbnail: None,
    }
}

fn receipt(chat: &str, ids: &[&str], kind: ReceiptType) -> wa_events::Receipt {
    let chat: Jid = chat.parse().expect("jid");
    wa_events::Receipt::builder()
        .message_ids(ids.iter().map(|id| (*id).into()).collect())
        .source(MessageSource {
            chat: chat.clone(),
            sender: chat,
            ..Default::default()
        })
        .timestamp(whatsapp_rust::wacore::time::now_utc())
        .r#type(kind)
        .offline(false)
        .build()
}

#[test]
fn group_checks_wait_for_every_recipient_and_do_not_read_earlier_messages() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let other = "12025550123@s.whatsapp.net";
    worker.archive.ensure_chat(group, "Group").unwrap();
    worker
        .archive
        .set_group_info(
            group,
            None,
            &[ME.into(), PEER_LID.into(), other.into()],
            false,
        )
        .unwrap();
    for (id, timestamp) in [("old", 100), ("new", 200)] {
        worker.store_message(
            Message {
                chat: group.into(),
                ..own_message(id, timestamp)
            },
            None,
            None,
        );
        assert!(worker.save_group_recipients(
            group,
            id,
            &[ME.into(), PEER_LID.into(), other.into()]
        ));
    }
    let send = |worker: &mut Worker, sender: &str, kind| {
        let mut receipt = receipt(group, &["new"], kind);
        receipt.source.sender = sender.parse().unwrap();
        receipt.source.is_group = true;
        worker.on_receipt(&receipt);
    };
    let status = |worker: &Worker, id| worker.archive.message(group, id).unwrap().unwrap().status;
    send(&mut worker, PEER_LID, ReceiptType::Read);
    send(&mut worker, ME, ReceiptType::Read);
    send(&mut worker, "12025550999@s.whatsapp.net", ReceiptType::Read);
    assert_eq!(status(&worker, "new"), Delivery::Sent);
    // A new alias or device is not another reader. Learning a mapping after
    // the first receipt must also merge its saved audience entry.
    worker.learn_lid("167650256810092", "4917663430455");
    send(&mut worker, PEER, ReceiptType::Read);
    send(
        &mut worker,
        "4917663430455:2@s.whatsapp.net",
        ReceiptType::Read,
    );
    assert_eq!(status(&worker, "new"), Delivery::Sent);
    send(&mut worker, other, ReceiptType::Delivered);
    assert_eq!(status(&worker, "new"), Delivery::Delivered);
    // Departures and joins do not rewrite the message's original audience.
    worker
        .archive
        .set_group_info(group, None, &[ME.into(), PEER.into()], false)
        .unwrap();
    send(&mut worker, PEER, ReceiptType::Read);
    assert_eq!(status(&worker, "new"), Delivery::Delivered);
    send(&mut worker, other, ReceiptType::Read);
    assert_eq!(status(&worker, "new"), Delivery::Read);
    assert_eq!(status(&worker, "old"), Delivery::Sent);
    send(&mut worker, PEER, ReceiptType::Delivered);
    assert_eq!(status(&worker, "new"), Delivery::Read);
}

fn sent_elsewhere(chat: &str, id: &str, timestamp: i64) -> (Arc<wa::Message>, MessageInfo) {
    let chat: Jid = chat.parse().unwrap();
    let info = MessageInfo {
        id: id.into(),
        source: MessageSource {
            chat: chat.clone(),
            sender: ME.parse().unwrap(),
            is_from_me: true,
            is_group: chat.is_group(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(timestamp).unwrap(),
        ..Default::default()
    };
    let message = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("sent from the phone".into());
        proto
    };
    (Arc::new(message), info)
}

#[test]
fn receipts_that_outrun_a_message_sent_elsewhere_still_move_its_ticks() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let now = crate::util::now();
    worker.store_message(own_message("before", now - 60), None, None);
    worker
        .archive
        .set_status(PEER, "before", Delivery::Delivered, now - 50)
        .unwrap();
    worker.on_receipt(&receipt(PEER, &["phone"], ReceiptType::Delivered));
    worker.on_receipt(&receipt(PEER, &["phone"], ReceiptType::Read));
    let (message, info) = sent_elsewhere(PEER, "phone", now);
    worker.ingest(&message, &info);
    let stored = worker.archive.message(PEER, "phone").unwrap().unwrap();
    assert_eq!(stored.status, Delivery::Read);
    assert!(stored.read_at.is_some() && stored.delivered_at.is_some());
    // As with a live read receipt, the earlier message was read too.
    assert_eq!(
        worker
            .archive
            .message(PEER, "before")
            .unwrap()
            .unwrap()
            .status,
        Delivery::Read
    );
}

#[test]
fn a_read_naming_an_edit_made_on_the_phone_counts_for_the_edited_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let now = crate::util::now();
    worker.archive.ensure_chat(group, "Group").unwrap();
    let (message, info) = sent_elsewhere(group, "original", now - 10);
    worker.ingest(&message, &info);
    worker.save_group_recipients(group, "original", &[PEER.into()]);
    let (_, edit_info) = sent_elsewhere(group, "edit", now - 5);
    let edit = {
        let mut key = wa::MessageKey::default();
        key.id = Some("original".into());
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(wa::Message::text("edited on the phone"));
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    worker.ingest(&Arc::new(edit), &edit_info);
    let mut read = receipt(group, &["edit"], ReceiptType::Read);
    read.source.sender = PEER.parse().unwrap();
    read.source.is_group = true;
    worker.on_receipt(&read);
    let rows = worker.archive.receipts(group, "original").unwrap();
    assert!(
        rows.iter()
            .any(|row| row.id == PEER && row.read_at.is_some())
    );
    assert!(worker.archive.receipts(group, "edit").unwrap().is_empty());
    assert_eq!(
        worker
            .archive
            .message(group, "original")
            .unwrap()
            .unwrap()
            .status,
        Delivery::Read
    );
}

#[tokio::test]
async fn an_edit_sent_from_here_is_kept_for_its_own_session_and_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let sent = |chat: &str, edit: &str, session| Command::EditSent {
        chat: chat.into(),
        id: "m".into(),
        edit: edit.into(),
        session,
    };
    let session = worker.account_session;
    // The chat moved to its phone number while the edit was being sent.
    worker.learn_lid("167650256810092", "4917663430455");
    worker
        .handle_command(sent("167650256810092@lid", "edit", session))
        .await;
    assert_eq!(worker.archive.receipt_target(PEER, "edit").unwrap(), "m");
    worker
        .handle_command(sent(PEER, "departed", session.wrapping_add(1)))
        .await;
    assert_eq!(
        worker.archive.receipt_target(PEER, "departed").unwrap(),
        "departed"
    );
}

#[test]
fn an_edit_from_history_counts_its_reads_without_giving_an_audience() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let now = crate::util::now();
    worker.archive.ensure_chat(group, "Group").unwrap();
    worker
        .archive
        .set_group_info(group, None, &[ME.into(), PEER.into()], false)
        .unwrap();
    // The read arrives before the history that names the edit.
    let mut read = receipt(group, &["edit"], ReceiptType::Read);
    read.source.sender = PEER.parse().unwrap();
    read.source.is_group = true;
    worker.on_receipt(&read);
    let snapshot = {
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        let mut key = wa::MessageKey::default();
        key.id = Some("original".into());
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(wa::Message::text("edited offline"));
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = group.into();
        let mut entry = history_entry(group, "edit", true, None, snapshot, Vec::new(), None);
        entry.message.get_or_insert_default().message_timestamp = Some(now as u64);
        proto.messages = vec![entry];
        proto
    });
    worker.apply_history(
        ParsedHistory {
            chats: vec![parsed],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    assert_eq!(
        worker.archive.receipt_target(group, "edit").unwrap(),
        "original"
    );
    let rows = worker.archive.receipts(group, "original").unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].read_at.is_some() && !rows[0].expected);
    assert!(
        !worker
            .archive
            .has_group_audience(group, "original")
            .unwrap()
    );
}

#[test]
fn history_applies_a_read_that_waited_for_an_already_edited_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let now = crate::util::now();
    // The phone's edit arrives, then a read naming it, then the message.
    worker.record_edit_id(PEER, "edit", "original");
    worker.on_receipt(&receipt(PEER, &["edit"], ReceiptType::Read));
    let snapshot = {
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        let mut key = wa::MessageKey::default();
        key.id = Some("original".into());
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(wa::Message::text("edited"));
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        let mut entry = history_entry(PEER, "edit", true, None, snapshot, Vec::new(), None);
        entry.message.get_or_insert_default().message_timestamp = Some((now - 60) as u64);
        proto.messages = vec![entry];
        proto
    });
    worker.apply_history(
        ParsedHistory {
            chats: vec![parsed],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    let stored = worker.archive.message(PEER, "original").unwrap().unwrap();
    assert_eq!(stored.status, Delivery::Read);
    assert!(stored.read_at.is_some());
}

#[tokio::test]
async fn a_group_message_sent_elsewhere_takes_the_current_members_as_its_audience() {
    let (mut worker, events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let other = "12025550123@s.whatsapp.net";
    let now = crate::util::now();
    worker.archive.ensure_chat(group, "Group").unwrap();
    worker
        .archive
        .set_group_info(group, None, &[ME.into(), PEER.into(), other.into()], false)
        .unwrap();
    let send = |worker: &mut Worker, sender: &str, alt: Option<&str>, kind| {
        let mut receipt = receipt(group, &["phone"], kind);
        receipt.source.sender = sender.parse().unwrap();
        receipt.source.sender_alt = alt.map(|alt| alt.parse().unwrap());
        receipt.source.is_group = true;
        worker.on_receipt(&receipt);
    };
    // A privacy-id reader, before the message itself arrives.
    send(&mut worker, PEER_LID, Some(PEER), ReceiptType::Read);
    let (message, info) = sent_elsewhere(group, "phone", now);
    worker.ingest(&message, &info);
    let status = |worker: &Worker| {
        worker
            .archive
            .message(group, "phone")
            .unwrap()
            .unwrap()
            .status
    };
    assert_eq!(status(&worker), Delivery::Sent);
    worker
        .handle_command(Command::WatchReceipts(Some((group.into(), "phone".into()))))
        .await;
    let latest = |events: &std::sync::mpsc::Receiver<Event>| {
        events
            .try_iter()
            .filter_map(|event| match event {
                Event::Receipts(receipts) => Some(receipts),
                _ => None,
            })
            .last()
            .expect("receipts")
    };
    let receipts = latest(&events);
    assert!(receipts.audience_known());
    assert_eq!(receipts.read().len(), 1);
    assert_eq!(
        receipts.read()[0].id,
        PEER,
        "the privacy id maps to the number"
    );
    assert_eq!(receipts.remaining(), 1);
    send(&mut worker, other, None, ReceiptType::Delivered);
    let receipts = latest(&events);
    assert_eq!(receipts.delivered()[0].id, other);
    assert_eq!(receipts.remaining(), 0);
    assert_eq!(status(&worker), Delivery::Delivered);
    send(&mut worker, other, None, ReceiptType::Read);
    assert_eq!(status(&worker), Delivery::Read);
    assert_eq!(latest(&events).read().len(), 2);
    worker.handle_command(Command::WatchReceipts(None)).await;
    send(&mut worker, other, None, ReceiptType::Played);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Receipts(_))),
        "a closed dialog is not followed"
    );
}

#[test]
fn history_keeps_ephemeral_metadata() {
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.ephemeral_expiration = Some(7_776_000);
        proto.ephemeral_setting_timestamp = Some(1_700_000_000);
        proto
    });

    assert_eq!(parsed.ephemeral_expiration, Some(7_776_000));
    assert_eq!(parsed.ephemeral_setting_timestamp, Some(1_700_000_000));
}

fn history_entry(
    chat: &str,
    id: &str,
    from_me: bool,
    participant: Option<&str>,
    message: wa::Message,
    reactions: Vec<wa::Reaction>,
    secret: Option<Vec<u8>>,
) -> wa::HistorySyncMsg {
    {
        let mut proto = wa::HistorySyncMsg::default();
        proto.message = MessageField::some({
            let mut proto = wa::WebMessageInfo::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(chat.into());
                proto.from_me = Some(from_me);
                proto.id = Some(id.into());
                proto.participant = participant.map(str::to_owned);
                proto
            });
            proto.message = MessageField::some(message);
            proto.message_timestamp = Some(100);
            proto.reactions = reactions;
            proto.message_secret = secret;
            proto
        });
        proto
    }
}

/// A pin for everyone of the message "target".
fn target_pin() -> wa::message::PinInChatMessage {
    let mut pin = wa::message::PinInChatMessage::default();
    pin.key = MessageField::some({
        let mut key = wa::MessageKey::default();
        key.id = Some("target".into());
        key
    });
    pin.r#type = Some(wa::message::pin_in_chat_message::Type::PinForAll);
    pin
}

#[test]
fn pin_action_reads_the_target_and_unpin_type() {
    let pin = target_pin();
    assert_eq!(
        pin_action(&pin, 604_800),
        Some(("target".into(), true, 604_800))
    );
    let mut unpin = pin;
    unpin.r#type = Some(wa::message::pin_in_chat_message::Type::UnpinForAll);
    assert_eq!(pin_action(&unpin, 0), Some(("target".into(), false, 0)));
}

#[test]
fn history_reads_a_pin_without_showing_it_as_a_message() {
    let message = {
        let mut proto = wa::Message::default();
        proto.pin_in_chat_message = MessageField::some(target_pin());
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_add_on_duration_in_secs = Some(604_800);
            proto
        });
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "pin",
            true,
            None,
            message,
            Vec::new(),
            None,
        )];
        proto
    });
    assert!(
        parsed.messages.is_empty(),
        "a pin is not a message of its own"
    );
    assert_eq!(parsed.pins.len(), 1);
    assert_eq!(parsed.pins[0].target, "target");
    assert!(parsed.pins[0].pinned);
    assert_eq!(parsed.pins[0].duration_secs, 604_800);
    assert!(
        parsed.pins[0].pinner.by_me,
        "the notice says who pinned it, and this one is ours"
    );
}

#[test]
fn history_restores_a_pin_attached_to_an_older_message() {
    let (mut worker, _, _, _) = worker();
    let now = crate::util::now();
    let mut body = wa::Message::default();
    body.conversation = Some("A pinned message".into());
    let mut entry = history_entry(PEER, "target", false, None, body, vec![], None);
    let mut pin = wa::PinInChat::default();
    pin.r#type = Some(wa::pin_in_chat::Type::PinForAll);
    pin.server_timestamp_ms = Some((now - 120) * 1000);
    let mut context = wa::MessageAddOnContextInfo::default();
    context.message_add_on_duration_in_secs = Some(86_400);
    pin.message_add_on_context_info = MessageField::some(context);
    let mut actor = wa::MessageKey::default();
    actor.id = Some("pin-action".into());
    actor.from_me = Some(true);
    pin.key = MessageField::some(actor);
    entry.message.get_or_insert_default().pin_in_chat = MessageField::some(pin);

    file_history_entries(&mut worker, vec![entry.clone()]);
    let pins = worker.archive.chat_pins(PEER, now).unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].id, "target");
    assert_eq!(pins[0].text, "A pinned message");
    assert_eq!(pins[0].pinned_at, now - 120);
    assert_eq!(pins[0].expires_at, now - 120 + 86_400);
    assert!(pins[0].pinner.by_me);

    worker.archive.unpin(PEER, "target", now).unwrap();
    file_history_entries(&mut worker, vec![entry]);
    assert!(worker.archive.chat_pins(PEER, now).unwrap().is_empty());
}

#[test]
fn history_restores_attached_pins_under_an_edited_messages_original_id() {
    let now = crate::util::now();
    let mut snapshot = wa::Message::default();
    let mut edit = wa::message::ProtocolMessage::default();
    edit.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
    let mut original_key = wa::MessageKey::default();
    original_key.id = Some("target".into());
    edit.key = MessageField::some(original_key);
    edit.edited_message = MessageField::some(wa::Message::text("Edited fixture"));
    snapshot.protocol_message = MessageField::some(edit);

    for add_on_format in [false, true] {
        let (mut worker, _, _, _) = worker();
        let mut entry = history_entry(PEER, "edit-id", true, None, snapshot.clone(), vec![], None);
        let info = entry.message.get_or_insert_default();
        if add_on_format {
            let mut action = wa::Message::default();
            action.pin_in_chat_message = MessageField::some(target_pin());
            let mut add_on = wa::MessageAddOn::default();
            add_on.message_add_on_type = Some(wa::message_add_on::MessageAddOnType::PinInChat);
            add_on.message_add_on = MessageField::some(action);
            add_on.server_timestamp_ms = Some(now * 1000);
            info.message_add_ons.push(add_on);
        } else {
            let mut pin = wa::PinInChat::default();
            pin.r#type = Some(wa::pin_in_chat::Type::PinForAll);
            pin.server_timestamp_ms = Some(now * 1000);
            info.pin_in_chat = MessageField::some(pin);
        }

        file_history_entries(&mut worker, vec![entry]);
        let pins = worker.archive.chat_pins(PEER, now).unwrap();
        assert_eq!(pins.len(), 1, "add-on format: {add_on_format}");
        assert_eq!(pins[0].id, "target");
        assert_eq!(pins[0].text, "Edited fixture");
    }
}

#[test]
fn history_applies_a_pin_add_on_when_the_entry_has_no_body() {
    let (mut worker, _, _, _) = worker();
    let now = crate::util::now();
    let mut body = wa::Message::default();
    body.conversation = Some("Already archived".into());
    let original = history_entry(PEER, "target", true, None, body, vec![], None);
    file_history_entries(&mut worker, vec![original.clone()]);
    worker
        .archive
        .pin(PEER, "target", now - 60, now + 60)
        .unwrap();

    let mut unpin = target_pin();
    unpin.r#type = Some(wa::message::pin_in_chat_message::Type::UnpinForAll);
    let mut action = wa::Message::default();
    action.pin_in_chat_message = MessageField::some(unpin);
    let mut add_on = wa::MessageAddOn::default();
    add_on.message_add_on_type = Some(wa::message_add_on::MessageAddOnType::PinInChat);
    add_on.message_add_on = MessageField::some(action);
    add_on.sender_timestamp_ms = Some(now * 1000);
    let mut entry = original;
    let envelope = entry.message.get_or_insert_default();
    envelope.message = MessageField::none();
    envelope.message_add_ons.push(add_on);
    file_history_entries(&mut worker, vec![entry]);

    assert!(worker.archive.chat_pins(PEER, now).unwrap().is_empty());
    assert!(worker.archive.message(PEER, "target").unwrap().is_some());
}

#[test]
fn reaction_emoji_prefers_text_then_grouping_key() {
    assert_eq!(
        reaction_emoji(Some("🏆"), Some("👍")).as_deref(),
        Some("🏆")
    );
    assert_eq!(reaction_emoji(Some(""), Some("🏆")).as_deref(), Some("🏆"));
    assert_eq!(reaction_emoji(None, Some("🏆")).as_deref(), Some("🏆"));
    assert_eq!(reaction_emoji(Some("  "), None), None);
}

#[test]
fn history_applies_a_standalone_custom_reaction_from_another_sender() {
    let group = "123-456@g.us";
    let reactor = "12025550999@s.whatsapp.net";
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = group.into();
        proto.messages = vec![
            history_entry(
                group,
                "photo",
                false,
                Some(PEER),
                {
                    let mut proto = wa::Message::default();
                    proto.conversation = Some("caption".into());
                    proto
                },
                Vec::new(),
                None,
            ),
            history_entry(
                group,
                "react",
                false,
                Some(reactor),
                {
                    let mut proto = wa::Message::default();
                    proto.reaction_message = MessageField::some({
                        let mut proto = wa::message::ReactionMessage::default();
                        proto.key = MessageField::some({
                            let mut proto = wa::MessageKey::default();
                            proto.remote_jid = Some(group.into());
                            proto.from_me = Some(false);
                            proto.id = Some("photo".into());
                            proto.participant = Some(PEER.into());
                            proto
                        });
                        proto.text = Some("🏆".into());
                        proto
                    });
                    proto
                },
                Vec::new(),
                None,
            ),
        ];
        proto
    });
    assert!(parsed.messages.iter().all(|message| message.id != "react"));
    assert_eq!(parsed.reactions.len(), 1);
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.apply_history(
        ParsedHistory {
            chats: vec![parsed],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    let stored = worker
        .archive
        .message(group, "photo")
        .unwrap()
        .expect("parent");
    assert_eq!(stored.reactions.len(), 1);
    assert_eq!(stored.reactions[0].emoji, "🏆");
    assert!(!stored.reactions[0].from_me);
    assert_eq!(stored.reactions[0].sender, reactor);
}

fn file_history_entries(worker: &mut Worker, messages: Vec<wa::HistorySyncMsg>) {
    file_history_entries_for(worker, PEER, messages);
}

fn file_history_entries_for(worker: &mut Worker, chat: &str, messages: Vec<wa::HistorySyncMsg>) {
    worker.apply_history(
        ParsedHistory {
            chats: vec![parse_conversation({
                let mut proto = wa::Conversation::default();
                proto.id = chat.into();
                proto.messages = messages;
                proto
            })],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        false,
    );
}

#[test]
fn history_diagnostics_describe_edit_snapshots_without_personal_data() {
    let edit = {
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("private-parent-id".into());
                proto
            });
            proto.edited_message = MessageField::some(wa::Message::text("Private fixture body"));
            proto
        });
        proto
    };
    let mut absent = history_entry(
        PEER,
        "private-missing-id",
        false,
        None,
        wa::Message::default(),
        Vec::new(),
        None,
    );
    let absent_info = absent.message.as_option_mut().unwrap();
    absent_info.message = MessageField::none();
    absent_info.message_stub_type = Some(wa::web_message_info::StubType::CIPHERTEXT);
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![
            history_entry(PEER, "private-edit-id", false, None, edit, Vec::new(), None),
            history_entry(
                PEER,
                "private-visible-id",
                false,
                None,
                wa::Message::text("Private fixture body"),
                Vec::new(),
                None,
            ),
            absent,
        ];
        proto
    });
    assert_eq!(parsed.diagnostics.entries, 3);
    assert_eq!(parsed.diagnostics.rekeyed_edit_snapshots, 1);
    assert_eq!(parsed.diagnostics.edit_snapshots, 1);
    assert_eq!(parsed.diagnostics.missing_body, 1);
    assert_eq!(parsed.diagnostics.ciphertext_stubs, 1);
    assert_eq!(parsed.messages.len(), 2);
    let report = format!("{:?}", parsed.diagnostics);
    assert!(!report.contains("private-"));
    assert!(!report.contains("Private fixture body"));
    assert!(!report.contains(PEER));
}

#[test]
fn history_fidelity_keeps_the_phones_order_within_one_second() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let entries = [("third", 3), ("first", 1), ("second", 2)]
        .into_iter()
        .map(|(id, order)| {
            let mut entry = history_entry(
                PEER,
                id,
                false,
                None,
                wa::Message::text(id),
                Vec::new(),
                None,
            );
            entry.msg_order_id = Some(order);
            entry
        })
        .collect();
    file_history_entries(&mut worker, entries);
    let messages = worker.archive.messages(PEER, None, 10).unwrap();
    assert_eq!(
        messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"],
    );
}

#[test]
fn history_fidelity_keeps_an_edited_reply_snapshot() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let edited = wa::Message::text_with_context("Updated fixture reply", {
        let mut proto = wa::ContextInfo::default();
        proto.stanza_id = Some("quoted-fixture".into());
        proto.participant = Some(PEER.into());
        proto.quoted_message = MessageField::some(wa::Message::text("Original fixture"));
        proto
    });
    let raw = {
        let mut proto = wa::Message::default();
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(vec![7; 32]);
            proto
        });
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("edited-reply".into());
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto
            });
            proto.edited_message = MessageField::some(edited);
            proto.timestamp_ms = Some(110_000);
            proto
        });
        proto
    };
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edited-reply",
            false,
            None,
            raw,
            Vec::new(),
            None,
        )],
    );
    let message = worker
        .archive
        .message(PEER, "edited-reply")
        .unwrap()
        .expect("an edited history row is a message, not disposable protocol traffic");
    assert_eq!(message.content, Content::text("Updated fixture reply"));
    assert_eq!(message.timestamp, 100, "keep the original send time");
    assert!(message.edited);
    let raw = worker.archive.raw(PEER, "edited-reply").unwrap().unwrap();
    let raw = wa::Message::decode_from_slice(&raw).unwrap();
    assert_eq!(classify(&raw), Some(Content::text("Updated fixture reply")));
    assert_eq!(
        raw.message_context_info.as_option().unwrap().message_secret,
        Some(vec![7; 32])
    );
    assert_eq!(message.quoted.unwrap().id, "quoted-fixture");
}

#[test]
fn history_fidelity_keeps_edit_wrappers_and_view_once_restrictions() {
    let edited = {
        let mut proto = wa::Message::default();
        proto.edited_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some(wa::Message::text("Updated fixture"));
            proto
        });
        proto
    };
    let protected = {
        let mut proto = wa::Message::default();
        proto.view_once_message_v2 = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some({
                let mut proto = wa::Message::default();
                proto.protocol_message = MessageField::some({
                    let mut proto = wa::message::ProtocolMessage::default();
                    proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("protected".into());
                        proto
                    });
                    proto.edited_message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.image_message = MessageField::some({
                            let mut proto = wa::message::ImageMessage::default();
                            proto.caption = Some("Updated fixture caption".into());
                            proto
                        });
                        proto
                    });
                    proto
                });
                proto
            });
            proto
        });
        proto
    };
    let (mut worker, _events, _inbox, _wa) = worker();
    file_history_entries(
        &mut worker,
        vec![
            history_entry(PEER, "wrapped", false, None, edited, Vec::new(), None),
            history_entry(PEER, "protected", false, None, protected, Vec::new(), None),
        ],
    );
    let wrapped = worker.archive.message(PEER, "wrapped").unwrap().unwrap();
    assert!(wrapped.edited);
    assert_eq!(wrapped.content, Content::text("Updated fixture"));
    let protected = worker.archive.message(PEER, "protected").unwrap().unwrap();
    assert!(matches!(
        protected.content,
        Content::PhoneOnly {
            view_once: true,
            ..
        }
    ));
    let raw = worker.archive.raw(PEER, "protected").unwrap().unwrap();
    assert!(wa::Message::decode_from_slice(&raw).unwrap().is_view_once());
}

#[test]
fn history_fidelity_replay_keeps_existing_edits_and_revokes() {
    let (mut worker, _events, _inbox, _wa) = worker();
    for (id, content, edited) in [
        ("edited", Content::text("Updated fixture"), true),
        ("revoked", Content::Revoked, false),
    ] {
        let entry = || {
            history_entry(
                PEER,
                id,
                false,
                None,
                wa::Message::text("Original fixture"),
                Vec::new(),
                None,
            )
        };
        file_history_entries(&mut worker, vec![entry()]);
        worker
            .archive
            .set_content(PEER, id, &content, edited)
            .unwrap();
        let raw = worker.archive.raw(PEER, id).unwrap();
        let mut replay = entry();
        replay.msg_order_id = Some(42);
        file_history_entries(&mut worker, vec![replay]);
        let stored = worker.archive.message(PEER, id).unwrap().unwrap();
        assert_eq!(stored.content, content);
        assert_eq!(stored.edited, edited);
        assert_eq!(stored.history_order, Some(42));
        assert_eq!(worker.archive.raw(PEER, id).unwrap(), raw);
    }
}

#[test]
fn mention_backfill_keeps_edited_bodies_mentions_and_media_paths() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let member = "12025550123@s.whatsapp.net";
    let original = || {
        wa::Message::text_with_context("Original @all", {
            let mut proto = wa::ContextInfo::default();
            proto.non_jid_mentions = Some(1);
            proto
        })
    };
    let image = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("Original @all".into());
            proto.mimetype = Some("image/jpeg".into());
            proto.context_info = MessageField::some({
                let mut proto = wa::ContextInfo::default();
                proto.non_jid_mentions = Some(1);
                proto
            });
            proto
        });
        proto
    };
    file_history_entries_for(
        &mut worker,
        group,
        vec![
            history_entry(
                group,
                "plain",
                false,
                Some(member),
                original(),
                vec![],
                None,
            ),
            history_entry(
                group,
                "edited-text",
                false,
                Some(member),
                original(),
                vec![],
                None,
            ),
            history_entry(
                group,
                "edited-image",
                false,
                Some(member),
                image,
                vec![],
                None,
            ),
        ],
    );
    let plain = worker.archive.message(group, "plain").unwrap().unwrap();
    worker
        .archive
        .set_derived(group, "plain", &plain.content, &[], None, false)
        .unwrap();
    let current_mentions = [MentionRef {
        user: "12025550123".into(),
        id: member.into(),
    }];
    worker
        .archive
        .set_edited_content(
            group,
            "edited-text",
            &Content::text("Corrected @12025550123"),
            &current_mentions,
        )
        .unwrap();
    let path = std::path::Path::new("/synthetic/edited-image.jpg");
    worker
        .archive
        .set_media_path(group, "edited-image", path)
        .unwrap();
    let mut edited_image = worker
        .archive
        .message(group, "edited-image")
        .unwrap()
        .unwrap()
        .content;
    if let Content::Image { caption, .. } = &mut edited_image {
        *caption = Some("Corrected caption".into());
    } else {
        panic!("image fixture was not classified");
    }
    worker
        .archive
        .set_edited_content(group, "edited-image", &edited_image, &current_mentions)
        .unwrap();
    worker.archive.set_meta("derived", "3").unwrap();

    worker.backfill();

    let plain = worker.archive.message(group, "plain").unwrap().unwrap();
    assert_eq!(plain.mentions, vec![crate::mentions::everyone_ref()]);
    let text = worker
        .archive
        .message(group, "edited-text")
        .unwrap()
        .unwrap();
    assert_eq!(text.content, Content::text("Corrected @12025550123"));
    assert_eq!(text.mentions, current_mentions);
    assert!(text.edited);
    let image = worker
        .archive
        .message(group, "edited-image")
        .unwrap()
        .unwrap();
    assert_eq!(image.content, edited_image);
    assert_eq!(image.mentions, current_mentions);
    assert!(image.edited);
    assert_eq!(
        worker.archive.meta("derived").unwrap().as_deref(),
        Some("4")
    );
}

/// Editing a file's caption sends the caption alone: the file keeps its
/// name, type, size and page count (#1515), whether the edit arrives live
/// or in history, before or after the original.
#[test]
fn a_caption_edit_keeps_the_attachments_details() {
    let document = |name: Option<&str>, caption: &str| {
        let mut document = wa::message::DocumentMessage::default();
        document.caption = Some(caption.into());
        if let Some(name) = name {
            document.file_name = Some(name.into());
            document.mimetype = Some("application/pdf".into());
            document.file_length = Some(4096);
            document.page_count = Some(3);
        }
        let mut proto = wa::Message::default();
        proto.document_message = MessageField::some(document);
        proto
    };
    let video = |full: bool, caption: &str| {
        let mut video = wa::message::VideoMessage::default();
        video.caption = Some(caption.into());
        if full {
            video.mimetype = Some("video/mp4".into());
            video.file_length = Some(2048);
            video.seconds = Some(7);
            video.width = Some(640);
            video.height = Some(360);
        }
        let mut proto = wa::Message::default();
        proto.video_message = MessageField::some(video);
        proto
    };
    let edit = |target: &str, body: wa::Message| {
        let mut key = wa::MessageKey::default();
        key.id = Some(target.into());
        let mut protocol = wa::message::ProtocolMessage::default();
        protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        protocol.key = MessageField::some(key);
        protocol.edited_message = MessageField::some(body);
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some(protocol);
        proto
    };
    let entry =
        |id: &str, body: wa::Message| history_entry(PEER, id, false, None, body, Vec::new(), None);
    let check = |worker: &Worker, how: &str| {
        let filed = worker.archive.message(PEER, "file").unwrap().unwrap();
        assert!(filed.edited, "{how}");
        let Content::Document {
            media,
            file_name,
            caption,
            pages,
        } = filed.content
        else {
            panic!("{how}: still a document");
        };
        assert_eq!(caption.as_deref(), Some("Fixed"), "{how}");
        assert_eq!(file_name, "report.pdf", "{how}");
        assert_eq!(media.mime, "application/pdf", "{how}");
        assert_eq!((media.size, pages), (4096, Some(3)), "{how}");
    };

    let (mut worker, _events, _inbox, _wa) = worker();
    file_history_entries_for(
        &mut worker,
        PEER,
        vec![
            entry("file", document(Some("report.pdf"), "Fxied")),
            entry("clip", video(true, "Fxied")),
        ],
    );
    for body in [
        edit("file", document(None, "Fixed")),
        edit("clip", video(false, "Fixed")),
    ] {
        let info = MessageInfo {
            id: "edit-event".into(),
            source: MessageSource {
                chat: PEER.parse().unwrap(),
                sender: PEER.parse().unwrap(),
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(120).unwrap(),
            ..Default::default()
        };
        worker.ingest(&Arc::new(body), &info);
    }
    check(&worker, "live");
    let clip = worker.archive.message(PEER, "clip").unwrap().unwrap();
    let Content::Video {
        media,
        seconds,
        caption,
        ..
    } = clip.content
    else {
        panic!("still a video");
    };
    assert_eq!(caption.as_deref(), Some("Fixed"));
    assert_eq!(
        (media.size, media.width, media.height, seconds),
        (2048, Some(640), Some(360), Some(7))
    );

    for edit_first in [false, true] {
        let (mut worker, _events, _inbox, _wa) = self::worker();
        let mut entries = vec![
            entry("file", document(Some("report.pdf"), "Fxied")),
            entry("edit-event", edit("file", document(None, "Fixed"))),
        ];
        if edit_first {
            entries.reverse();
        }
        for entry in entries {
            file_history_entries_for(&mut worker, PEER, vec![entry]);
        }
        check(&worker, "history");
    }
}

#[test]
fn live_edits_replace_everyone_and_participant_mentions() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let group = "123-456@g.us";
    let sender = "12025550123@s.whatsapp.net";
    let member = "12025550999@s.whatsapp.net";
    file_history_entries_for(
        &mut worker,
        group,
        vec![history_entry(
            group,
            "target",
            false,
            Some(sender),
            wa::Message::text("Original"),
            vec![],
            None,
        )],
    );
    let ingest_edit = |worker: &mut Worker, body: wa::Message| {
        let edit = Arc::new({
            let mut proto = wa::Message::default();
            proto.protocol_message = MessageField::some({
                let mut proto = wa::message::ProtocolMessage::default();
                proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                proto.key = MessageField::some({
                    let mut proto = wa::MessageKey::default();
                    proto.id = Some("target".into());
                    proto
                });
                proto.edited_message = MessageField::some(body);
                proto
            });
            proto
        });
        let info = MessageInfo {
            id: "edit-event".into(),
            source: MessageSource {
                chat: group.parse().unwrap(),
                sender: sender.parse().unwrap(),
                is_group: true,
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(120).unwrap(),
            ..Default::default()
        };
        worker.ingest(&edit, &info);
    };
    ingest_edit(&mut worker, {
        let mut proto = wa::Message::default();
        proto.ephemeral_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some(wa::Message::text_with_context(
                "Edited @all @12025550999",
                {
                    let mut proto = wa::ContextInfo::default();
                    proto.non_jid_mentions = Some(1);
                    proto.mentioned_jid = vec![member.into()];
                    proto
                },
            ));
            proto
        });
        proto
    });
    let updated = worker.archive.message(group, "target").unwrap().unwrap();
    assert_eq!(updated.content, Content::text("Edited @all @12025550999"));
    assert_eq!(
        updated.mentions,
        vec![
            MentionRef {
                user: "12025550999".into(),
                id: member.into(),
            },
            crate::mentions::everyone_ref(),
        ]
    );
    ingest_edit(&mut worker, wa::Message::text("No mentions now"));
    let updated = worker.archive.message(group, "target").unwrap().unwrap();
    assert_eq!(updated.content, Content::text("No mentions now"));
    assert!(updated.mentions.is_empty());
    assert!(updated.edited);

    let original_image = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("Original caption".into());
            proto.mimetype = Some("image/jpeg".into());
            proto
        });
        proto
    };
    file_history_entries_for(
        &mut worker,
        group,
        vec![history_entry(
            group,
            "image-target",
            false,
            Some(sender),
            original_image,
            vec![],
            None,
        )],
    );
    let path = std::path::Path::new("/synthetic/live-edit.jpg");
    worker
        .archive
        .set_media_path(group, "image-target", path)
        .unwrap();
    let edited_image = Arc::new({
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("image-target".into());
                proto
            });
            proto.edited_message = MessageField::some({
                let mut proto = wa::Message::default();
                proto.image_message = MessageField::some({
                    let mut proto = wa::message::ImageMessage::default();
                    proto.caption = Some("Caption @all".into());
                    proto.mimetype = Some("image/jpeg".into());
                    proto.context_info = MessageField::some({
                        let mut proto = wa::ContextInfo::default();
                        proto.non_jid_mentions = Some(1);
                        proto
                    });
                    proto
                });
                proto
            });
            proto
        });
        proto
    });
    let info = MessageInfo {
        id: "image-edit-event".into(),
        source: MessageSource {
            chat: group.parse().unwrap(),
            sender: sender.parse().unwrap(),
            is_group: true,
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(121).unwrap(),
        ..Default::default()
    };
    worker.ingest(&edited_image, &info);
    let updated = worker
        .archive
        .message(group, "image-target")
        .unwrap()
        .unwrap();
    assert_eq!(updated.mentions, vec![crate::mentions::everyone_ref()]);
    match updated.content {
        Content::Image { caption, media, .. } => {
            assert_eq!(caption.as_deref(), Some("Caption @all"));
            assert_eq!(media.path.as_deref(), Some(path));
        }
        other => panic!("unexpected edited image: {other:?}"),
    }
}

#[test]
fn history_fidelity_rekeys_an_edited_history_snapshot_to_its_original() {
    let raw = {
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("original-id".into());
                proto
            });
            proto.edited_message = MessageField::some(wa::Message::text("Updated fixture"));
            proto
        });
        proto
    };
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "separate-edit-id",
            false,
            None,
            raw,
            Vec::new(),
            None,
        )];
        proto
    });
    assert_eq!(parsed.messages.len(), 1);
    assert_eq!(parsed.messages[0].id, "original-id");
    assert_eq!(parsed.messages[0].content, Content::text("Updated fixture"));
    assert!(parsed.messages[0].edited);
    assert_eq!(parsed.messages[0].timestamp, 100);
}

/// An edit WhatsApp sealed with the original's secret, as history carries
/// one made before linking (#582). The author edits, so the author is
/// both the original's sender and the editor.
fn sealed_edit(target: &str, author: &str, secret: &[u8], text: &str) -> wa::Message {
    use whatsapp_rust::wacore::message_edit::{MessageEditContext, encrypt_message_edit};
    let inner = {
        let mut proto = wa::Message::default();
        proto.protocol_message = MessageField::some({
            let mut proto = wa::message::ProtocolMessage::default();
            proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some(target.into());
                proto
            });
            proto.edited_message = MessageField::some(wa::Message::text(text));
            proto
        });
        proto
    };
    let (payload, iv) = encrypt_message_edit(
        &inner,
        secret,
        &MessageEditContext {
            original_msg_id: target,
            original_sender_jid: author,
            editor_jid: author,
        },
    )
    .unwrap();
    let mut proto = wa::Message::default();
    proto.secret_encrypted_message = MessageField::some({
        let mut proto = wa::message::SecretEncryptedMessage::default();
        proto.secret_enc_type =
            Some(wa::message::secret_encrypted_message::SecretEncType::MESSAGE_EDIT);
        proto.target_message_key = MessageField::some({
            let mut proto = wa::MessageKey::default();
            proto.id = Some(target.into());
            proto.remote_jid = Some(author.into());
            proto
        });
        proto.enc_payload = Some(payload);
        proto.enc_iv = Some(iv.to_vec());
        proto
    });
    proto
}

#[test]
fn history_parses_a_sealed_edit_under_its_original() {
    let secret = [7u8; 32];
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &secret, "Edited fixture"),
            Vec::new(),
            None,
        )];
        proto
    });
    assert_eq!(parsed.diagnostics.unclassified, 0);
    assert_eq!(parsed.diagnostics.encrypted_edits, 1);
    assert_eq!(parsed.messages.len(), 1);
    assert_eq!(parsed.messages[0].id, "original-id");
    assert!(parsed.messages[0].edited);
    assert!(parsed.messages[0].sealed_edit.is_some());
    assert!(parsed.messages[0].poll_secret.is_none());
}

#[test]
fn history_files_a_sealed_edit_without_its_original() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let secret = vec![9u8; 32];
    // The phone's entry for the edited message names its secret.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &secret, "Edited fixture"),
            Vec::new(),
            Some(secret.clone()),
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .expect("the edited message is filed under its own id");
    assert_eq!(row.content, Content::text("Edited fixture"));
    assert!(row.edited);
    assert_eq!(row.timestamp, 100);
    assert!(
        worker
            .archive
            .message(PEER, "edit-envelope")
            .unwrap()
            .is_none()
    );
    // Its secret stays with it, so later reactions to it can be opened.
    let raw = worker.archive.raw(PEER, "original-id").unwrap().unwrap();
    assert_eq!(message_secret_from_raw(&raw), Some(secret));
}

#[test]
fn history_applies_a_sealed_edit_with_the_archived_originals_secret() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let secret = vec![5u8; 32];
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "original-id",
            false,
            None,
            wa::Message::text("Before editing"),
            Vec::new(),
            Some(secret.clone()),
        )],
    );
    // A later chunk carries the edit alone, without a secret of its own.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &secret, "Edited fixture"),
            Vec::new(),
            None,
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .unwrap();
    assert_eq!(row.content, Content::text("Edited fixture"));
    assert!(row.edited);
    // A replay of the original does not undo it.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "original-id",
            false,
            None,
            wa::Message::text("Before editing"),
            Vec::new(),
            Some(secret),
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .unwrap();
    assert_eq!(row.content, Content::text("Edited fixture"));
}

#[test]
fn history_leaves_a_sealed_edit_it_cannot_open() {
    let (mut worker, _events, _inbox, _wa) = worker();
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "original-id",
            false,
            None,
            wa::Message::text("Before editing"),
            Vec::new(),
            None,
        )],
    );
    // Sealed with a secret nobody here knows.
    file_history_entries(
        &mut worker,
        vec![history_entry(
            PEER,
            "edit-envelope",
            false,
            None,
            sealed_edit("original-id", PEER, &[3u8; 32], "Edited fixture"),
            Vec::new(),
            Some(vec![4u8; 32]),
        )],
    );
    let row = worker
        .archive
        .message(PEER, "original-id")
        .unwrap()
        .unwrap();
    assert_eq!(row.content, Content::text("Before editing"));
    assert!(!row.edited);
}

// WA Web 2.3000.1045368834, whatspec 1a441f0329c941fcdb238490a6c604550d8a9939:
// WAWebParseHistorySyncProtocolMessageEditProto keeps base metadata, parses
// editedMessage, then replaces id with protocol.key. The outer key identifies
// the latest edit; it need not identify a separate event or an archived row.
#[test]
fn history_fidelity_restores_rekeyed_reply_without_an_original() {
    for original_present in [false, true] {
        let (mut worker, _events, _inbox, _wa) = worker();
        if original_present {
            file_history_entries(
                &mut worker,
                vec![history_entry(
                    PEER,
                    "original-reply",
                    false,
                    None,
                    wa::Message::text("Before editing"),
                    Vec::new(),
                    None,
                )],
            );
        }
        let snapshot = || {
            let body = wa::Message::text_with_context("Updated fixture reply", {
                let mut proto = wa::ContextInfo::default();
                proto.stanza_id = Some("quoted-fixture".into());
                proto.participant = Some(ME.into());
                proto.quoted_message = MessageField::some(wa::Message::text("Earlier fixture"));
                proto
            });
            let mut entry = history_entry(
                PEER,
                "latest-edit-id",
                false,
                None,
                {
                    let mut proto = wa::Message::default();
                    proto.protocol_message = MessageField::some({
                        let mut proto = wa::message::ProtocolMessage::default();
                        proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                        proto.key = MessageField::some({
                            let mut proto = wa::MessageKey::default();
                            proto.id = Some("original-reply".into());
                            // Inner keys may use the sender's perspective.
                            proto.from_me = Some(true);
                            proto
                        });
                        proto.edited_message = MessageField::some(body);
                        proto.timestamp_ms = Some(115_000);
                        proto
                    });
                    proto
                },
                Vec::new(),
                Some(vec![7; 32]),
            );
            entry.msg_order_id = Some(5);
            entry
        };
        // Replaying the same snapshot must also keep a single original row.
        for _ in 0..2 {
            file_history_entries(&mut worker, vec![snapshot()]);
            let messages = worker.archive.messages(PEER, None, 10).unwrap();
            assert_eq!(messages.len(), 1);
            let row = &messages[0];
            assert_eq!(row.id, "original-reply");
            assert_eq!(
                row.timestamp, 100,
                "history envelope supplies the send time"
            );
            assert_eq!(row.history_order, Some(5));
            assert_eq!(row.sender, PEER);
            assert!(!row.from_me);
            assert!(row.edited);
            assert_eq!(row.content, Content::text("Updated fixture reply"));
            assert_eq!(row.quoted.as_ref().unwrap().id, "quoted-fixture");
            let raw = worker.archive.raw(PEER, &row.id).unwrap().unwrap();
            assert_eq!(
                classify(&wa::Message::decode_from_slice(&raw).unwrap()),
                Some(row.content.clone())
            );
            assert_eq!(message_secret_from_raw(&raw), Some(vec![7; 32]));
            assert!(
                worker
                    .archive
                    .message(PEER, "latest-edit-id")
                    .unwrap()
                    .is_none()
            );
        }
        worker
            .archive
            .delete_message(PEER, "original-reply")
            .unwrap();
        file_history_entries(&mut worker, vec![snapshot()]);
        assert!(
            worker.archive.messages(PEER, None, 10).unwrap().is_empty(),
            "a rekeyed snapshot must respect the original message's deletion"
        );
    }
}

#[test]
fn history_fidelity_rejects_edit_snapshots_without_a_target_or_body() {
    for (target, body) in [
        (None, Some(wa::Message::text("Fixture"))),
        (Some(""), Some(wa::Message::text("Fixture"))),
        (Some("original"), None),
    ] {
        let parsed = parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.messages = vec![history_entry(
                PEER,
                "edit-id",
                false,
                None,
                {
                    let mut proto = wa::Message::default();
                    proto.protocol_message = MessageField::some({
                        let mut proto = wa::message::ProtocolMessage::default();
                        proto.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
                        proto.key = MessageField::some({
                            let mut proto = wa::MessageKey::default();
                            proto.id = target.map(str::to_owned);
                            proto
                        });
                        proto.edited_message = body.into();
                        proto
                    });
                    proto
                },
                Vec::new(),
                None,
            )];
            proto
        });
        assert!(parsed.messages.is_empty());
        assert_eq!(parsed.diagnostics.invalid_edits, 1);
    }
}

/// The info panel's listing follows the archive: a picture, a document
/// or a linked text filed, imported, deleted or cleared says so, once per
/// change; a page, a receipt, a reaction, plain text and a duplicate
/// delivery do not.
#[test]
fn listable_archive_changes_are_reported_once_and_others_are_not() {
    use crate::model::{Content, Media, Message};
    let (mut worker, events, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let changes = |events: &std::sync::mpsc::Receiver<Event>| -> Vec<String> {
        events
            .try_iter()
            .filter_map(|event| match event {
                Event::ChatSharedChanged(chat) => Some(chat),
                _ => None,
            })
            .collect()
    };
    let photo = Message {
        content: Content::Image {
            motion: None,
            caption: None,
            media: Media {
                album: None,
                mime: "image/jpeg".into(),
                size: 1,
                width: None,
                height: None,
                path: None,
                state: Default::default(),
            },
        },
        ..own_message("photo", 100)
    };
    worker.store_message(photo.clone(), None, None);
    assert_eq!(
        changes(&events),
        [PEER],
        "the first picture in an empty chat"
    );
    worker.store_message(photo, None, None);
    assert!(
        changes(&events).is_empty(),
        "the same picture delivered again"
    );
    worker.store_message(own_message("plain", 101), None, None);
    assert!(changes(&events).is_empty(), "text without a link");
    worker.send_page(&PEER.to_owned(), None);
    worker.emit_message(PEER, "photo");
    worker.store_plain_reaction(
        PEER,
        PEER,
        false,
        &{
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.id = Some("photo".into());
                proto
            });
            proto.text = Some("❤️".into());
            proto
        },
        102,
    );
    assert!(changes(&events).is_empty(), "a page, a receipt, a reaction");
    // A document imported from the phone's history.
    let history = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "notes",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.document_message = MessageField::some({
                    let mut proto = wa::message::DocumentMessage::default();
                    proto.mimetype = Some("application/pdf".into());
                    proto.file_name = Some("Notes.pdf".into());
                    proto.file_length = Some(10);
                    proto
                });
                proto
            },
            Vec::new(),
            None,
        )];
        proto
    });
    worker.apply_history(
        ParsedHistory {
            chats: vec![history],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        false,
    );
    assert_eq!(changes(&events), [PEER], "an imported document");
    // A deletion WhatsApp accepted, for this account.
    worker.me_pn = Some("15550001111".into());
    worker.delete_message_here(PEER, "notes");
    assert_eq!(changes(&events), [PEER], "a deleted document");
    worker.delete_message_here(PEER, "plain");
    assert!(changes(&events).is_empty(), "a deleted plain text");
    assert!(worker.empty_chat(PEER, i64::MAX, false, false));
    assert_eq!(changes(&events), [PEER], "a cleared chat");
}

#[test]
fn history_reads_aggregated_reactions_from_grouping_key() {
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "photo",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.conversation = Some("caption".into());
                proto
            },
            vec![{
                let mut proto = wa::Reaction::default();
                proto.key = MessageField::some({
                    let mut proto = wa::MessageKey::default();
                    proto.from_me = Some(false);
                    proto.participant = Some(PEER.into());
                    proto
                });
                proto.grouping_key = Some("🏆".into());
                proto
            }],
            None,
        )];
        proto
    });
    assert_eq!(parsed.messages[0].reactions.len(), 1);
    assert_eq!(parsed.messages[0].reactions[0].2, "🏆");
    assert!(!parsed.messages[0].reactions[0].1);
}

#[test]
fn live_grouping_key_reaction_from_another_sender_is_stored() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Ada").unwrap();
    worker
        .archive
        .insert_message(&incoming("photo", 10), None)
        .unwrap();
    let raw = {
        let mut proto = wa::Message::default();
        proto.reaction_message = MessageField::some({
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some("photo".into());
                proto
            });
            proto.grouping_key = Some("🏆".into());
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
        timestamp: whatsapp_rust::wacore::time::from_secs(20).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    let stored = worker
        .archive
        .message(PEER, "photo")
        .unwrap()
        .expect("parent");
    assert_eq!(stored.reactions.len(), 1);
    assert_eq!(stored.reactions[0].emoji, "🏆");
    assert!(!stored.reactions[0].from_me);
    assert_eq!(stored.reactions[0].sender, PEER);
}

#[test]
fn a_reaction_to_our_message_raises_the_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Ada").unwrap();
    worker
        .archive
        .insert_message(&own_message("ours", 10), None)
        .unwrap();
    worker
        .archive
        .insert_message(&incoming("theirs", 11), None)
        .unwrap();
    let activity = |worker: &Worker| worker.archive.chat(PEER).unwrap().unwrap().last_activity;
    let before = activity(&worker);
    let react = |worker: &mut Worker, target: &str, emoji: &str, at: i64| {
        let reaction = {
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.id = Some(target.into());
                proto
            });
            proto.text = Some(emoji.into());
            proto.sender_timestamp_ms = Some(at * 1000);
            proto
        };
        worker.store_plain_reaction(PEER, PEER, false, &reaction, at * 1000);
    };

    react(&mut worker, "theirs", "👍", 500);
    assert_eq!(activity(&worker), before, "only reactions to our messages");
    react(&mut worker, "ours", "", 600);
    assert_eq!(activity(&worker), before, "a removal raises nothing");
    react(&mut worker, "ours", "❤️", 700);
    assert_eq!(activity(&worker), 700);
    assert_eq!(
        worker
            .archive
            .message(PEER, "ours")
            .unwrap()
            .unwrap()
            .reactions[0]
            .emoji,
        "❤️"
    );
}

#[test]
fn live_encrypted_custom_reaction_from_another_sender_is_stored() {
    let secret = [0x42u8; 32];
    let reactor = "12025550999@s.whatsapp.net";
    let (payload, iv) = whatsapp_rust::wacore::reaction::encrypt_reaction_with_secret(
        "🏆",
        1_700_000_000_123,
        &secret,
        "photo",
        PEER,
        reactor,
    )
    .expect("encrypt");
    let parent_raw = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("caption".into());
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(secret.to_vec());
            proto
        });
        proto
    };
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Ada").unwrap();
    worker
        .archive
        .insert_message(&incoming("photo", 10), Some(&parent_raw.encode_to_vec()))
        .unwrap();
    let raw = {
        let mut proto = wa::Message::default();
        proto.enc_reaction_message = MessageField::some({
            let mut proto = wa::message::EncReactionMessage::default();
            proto.target_message_key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some("photo".into());
                proto.participant = Some(PEER.into());
                proto
            });
            proto.enc_payload = Some(payload);
            proto.enc_iv = Some(iv.to_vec());
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: reactor.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(20).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    let stored = worker
        .archive
        .message(PEER, "photo")
        .unwrap()
        .expect("parent");
    assert_eq!(stored.reactions.len(), 1);
    assert_eq!(stored.reactions[0].emoji, "🏆");
    assert_eq!(stored.reactions[0].sender, reactor);
    assert!(!stored.reactions[0].from_me);
}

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
            .is_lid_addressing_mode(false)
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

#[tokio::test]
async fn own_typing_is_hidden_in_self_direct_and_group_chats() {
    let (mut worker, events, _inbox, _wa) = worker();
    let device = ME.replacen('@', ":2@", 1);
    let own_lid = "9000001@lid";
    worker.me_lid = Some(own_lid.into());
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

#[test]
fn partial_group_history_receipts_do_not_override_the_phone_aggregate() {
    use wa::web_message_info::Status;
    let parsed = |chat: &str, status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = chat.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("history".into());
                        proto.from_me = Some(true);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.conversation = Some("hello".into());
                        proto
                    });
                    proto.status = Some(status);
                    proto.user_receipt = vec![{
                        let mut proto = wa::UserReceipt::default();
                        proto.user_jid = PEER.into();
                        proto.read_timestamp = Some(123);
                        proto
                    }];
                    proto
                });
                proto
            }];
            proto
        })
    };
    assert_eq!(
        parsed("123-456@g.us", Status::SERVER_ACK).messages[0].status,
        Delivery::Sent
    );
    assert_eq!(
        parsed("123-456@g.us", Status::DELIVERY_ACK).messages[0].status,
        Delivery::Delivered
    );
    assert_eq!(
        parsed("123-456@g.us", Status::READ).messages[0].status,
        Delivery::Read
    );
    assert_eq!(
        parsed(PEER, Status::SERVER_ACK).messages[0].status,
        Delivery::Read
    );
}

#[test]
fn history_keeps_their_voice_message_played_on_the_phone() {
    use wa::web_message_info::Status;
    let parsed = |status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("voice".into());
                        proto.from_me = Some(false);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.audio_message = MessageField::some({
                            let mut proto = wa::message::AudioMessage::default();
                            proto.ptt = Some(true);
                            proto
                        });
                        proto
                    });
                    proto.status = Some(status);
                    proto
                });
                proto
            }];
            proto
        })
        .messages[0]
            .status
    };
    assert_eq!(parsed(Status::PLAYED), Delivery::Played);
    assert_eq!(parsed(Status::READ), Delivery::None);
    assert_eq!(parsed(Status::DELIVERY_ACK), Delivery::None);
}

#[test]
fn history_tells_the_transcript_of_a_voice_message_played_since() {
    use wa::web_message_info::Status;
    let (mut worker, events, _inbox, _wa) = worker();
    let entry = |status| {
        let mut entry = history_entry(
            PEER,
            "voice",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.audio_message = MessageField::some({
                    let mut proto = wa::message::AudioMessage::default();
                    proto.ptt = Some(true);
                    proto
                });
                proto
            },
            Vec::new(),
            None,
        );
        entry.message.as_option_mut().unwrap().status = Some(status);
        entry
    };
    file_history_entries(&mut worker, vec![entry(Status::DELIVERY_ACK)]);
    while events.try_recv().is_ok() {}
    // A replay that says the phone played it updates the row on screen.
    file_history_entries(&mut worker, vec![entry(Status::PLAYED)]);
    let told = std::iter::from_fn(|| events.try_recv().ok()).any(|event| {
        matches!(event, Event::MessageUpdated(message)
                if message.id == "voice" && message.status == Delivery::Played)
    });
    assert!(
        told,
        "the played voice message was not sent to the transcript"
    );
}

#[test]
fn history_receipts_date_direct_ticks_and_fill_group_message_info() {
    use wa::web_message_info::Status;
    let conversation = |chat: &str, status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = chat.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some("history".into());
                        proto.from_me = Some(true);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.conversation = Some("hello".into());
                        proto
                    });
                    proto.message_timestamp = Some(90);
                    proto.status = Some(status);
                    proto.user_receipt = vec![{
                        let mut proto = wa::UserReceipt::default();
                        proto.user_jid = PEER.into();
                        proto.receipt_timestamp = Some(100);
                        proto.read_timestamp = Some(123);
                        proto
                    }];
                    proto
                });
                proto
            }];
            proto
        })
    };
    let group = "123-456@g.us";
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.apply_history(
        ParsedHistory {
            chats: vec![
                conversation(PEER, Status::DELIVERY_ACK),
                conversation(group, Status::DELIVERY_ACK),
            ],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    let direct = worker.archive.message(PEER, "history").unwrap().unwrap();
    assert_eq!(direct.delivered_at, Some(100));
    let grouped = worker.archive.message(group, "history").unwrap().unwrap();
    assert_eq!(grouped.status, Delivery::Delivered, "the phone's aggregate");
    assert_eq!(grouped.read_at, None);
    let receipts = worker.archive.receipts(group, "history").unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].id, PEER);
    assert!(!receipts[0].expected, "a partial list is not the audience");
    assert_eq!(receipts[0].read_at, Some(123));
}

#[test]
fn a_zero_history_receipt_time_neither_reads_nor_dates_a_message() {
    use wa::web_message_info::Status;
    let conversation = |id: &str, status| {
        parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.messages = vec![{
                let mut proto = wa::HistorySyncMsg::default();
                proto.message = MessageField::some({
                    let mut proto = wa::WebMessageInfo::default();
                    proto.key = MessageField::some({
                        let mut proto = wa::MessageKey::default();
                        proto.id = Some(id.into());
                        proto.from_me = Some(true);
                        proto
                    });
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.conversation = Some("hello".into());
                        proto
                    });
                    proto.message_timestamp = Some(90);
                    proto.status = Some(status);
                    proto.user_receipt = vec![{
                        let mut proto = wa::UserReceipt::default();
                        proto.user_jid = PEER.into();
                        proto.receipt_timestamp = Some(100);
                        proto.read_timestamp = Some(0);
                        proto
                    }];
                    proto
                });
                proto
            }];
            proto
        })
    };
    // A contact who hides read receipts: the phone says delivered.
    let hidden = conversation("hidden", Status::DELIVERY_ACK);
    assert_eq!(hidden.messages[0].status, Delivery::Delivered);
    let (mut worker, _events, _inbox, _wa) = worker();
    let mut chats = vec![hidden];
    // The phone says read, but the receipt carries no read time.
    chats[0]
        .messages
        .extend(conversation("read", Status::READ).messages);
    worker.apply_history(
        ParsedHistory {
            chats,
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    let hidden = worker.archive.message(PEER, "hidden").unwrap().unwrap();
    assert_eq!(hidden.status, Delivery::Delivered);
    assert_eq!(hidden.read_at, None);
    assert_eq!(hidden.delivered_at, Some(100));
    let read = worker.archive.message(PEER, "read").unwrap().unwrap();
    assert_eq!(read.status, Delivery::Read);
    assert_eq!(
        read.read_at, None,
        "\"Message info\" says the time was not recorded"
    );
}

/// The cache is measured by kind and emptied without touching a download
/// still being written.
#[test]
fn the_media_cache_is_measured_and_emptied_but_not_mid_download() {
    let root = tempfile::tempdir().expect("temp");
    let dir = root.path().join("media");
    assert_eq!(
        measure_media(&dir).expect("an absent cache is empty"),
        crate::model::StorageStats::default()
    );
    std::fs::create_dir_all(dir.join("cards")).expect("dirs");
    for (name, bytes) in [
        ("a.jpg", 10),
        ("b.mp4", 20),
        ("c.webp", 3),
        ("cards/d.pdf", 4),
        (".e.part", 99),
    ] {
        std::fs::write(dir.join(name), vec![0u8; bytes]).expect("write");
    }
    let stats = measure_media(&dir).expect("measured");
    assert_eq!(
        stats.files_total(),
        4,
        "the download in progress is left out"
    );
    assert_eq!(stats.bytes_total(), 37);
    assert_eq!((stats.other, stats.other_bytes), (1, 4));
    clear_media(&dir).expect("cleared");
    assert_eq!(measure_media(&dir).expect("measured").files_total(), 0);
    assert!(
        dir.join(".e.part").exists(),
        "a download still being written stays"
    );
    assert!(dir.join("cards").is_dir(), "the folders stay");
}

/// After the cache is emptied, the archive forgets the files that went,
/// so they download again, and keeps a file in a chosen download folder.
#[tokio::test]
async fn a_cleared_cache_is_forgotten_by_the_archive_only_where_it_was() {
    use crate::model::{Media, MediaState};
    let (mut worker, events, _inbox, _wa) = receipt_tests::worker();
    let elsewhere = tempfile::tempdir().expect("temp");
    let cache = worker.dirs.media_cache_dir();
    std::fs::create_dir_all(&cache).expect("cache");
    let cached = cache.join("photo.jpg");
    let kept = elsewhere.path().join("kept.jpg");
    for (id, path) in [("photo", &cached), ("kept", &kept)] {
        std::fs::write(path, b"jpeg").expect("file");
        let mut picture = incoming(id, 100);
        picture.content = Content::Image {
            motion: None,
            media: Media {
                mime: "image/jpeg".into(),
                size: 4,
                width: None,
                height: None,
                album: None,
                path: None,
                state: MediaState::Idle,
            },
            caption: None,
        };
        worker.store_message(picture, None, None);
        worker
            .archive
            .set_media_path(PEER, id, path)
            .expect("path")
            .expect("row");
    }
    clear_media(&cache).expect("cleared");
    worker
        .handle_command(Command::StorageMeasured {
            stats: Some(measure_media(&cache).expect("measured")),
            token: 7,
            cleared: true,
        })
        .await;
    let path = |id: &str| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("row")
            .content
            .media()
            .and_then(|media| media.path.clone())
    };
    assert_eq!(path("photo"), None, "the cached photo downloads again");
    assert_eq!(
        path("kept"),
        Some(kept.clone()),
        "a chosen folder's file stays"
    );
    assert!(kept.exists());
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::StorageStats { token: 7, cleared: true, stats: Some(stats) }
            if stats.files_total() == 0
    )));
}

/// A duplicate delivery or a history replay reclassifies the same message,
/// and a fresh classification carries no local path. Replacing the row with
/// it dropped the file that is already on the computer, so the bubble went
/// back to offering the download.
#[tokio::test]
async fn a_duplicate_delivery_keeps_the_downloaded_file() {
    use crate::model::{Media, MediaState};
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    let mut picture = incoming("photo", 100);
    picture.content = Content::Image {
        motion: None,
        media: Media {
            mime: "image/jpeg".into(),
            size: 10,
            width: None,
            height: None,
            album: None,
            path: None,
            state: MediaState::Idle,
        },
        caption: None,
    };
    worker.store_message(picture.clone(), None, None);
    let chat = PEER.to_owned();
    let downloaded = std::path::PathBuf::from("/tmp/cosmiczap-photo.jpg");
    worker
        .archive
        .set_media_path(&chat, "photo", &downloaded)
        .expect("path")
        .expect("row");

    // The same message arrives again, as history replay or a redelivery.
    worker.store_message(picture, None, None);

    let stored = worker
        .archive
        .message(&chat, "photo")
        .expect("read")
        .expect("row");
    let Some(media) = stored.content.media() else {
        panic!("the picture is still a picture");
    };
    assert_eq!(
        media.path.as_deref(),
        Some(downloaded.as_path()),
        "the file on the computer survives the replay"
    );

    // And again through history sync, which files messages on its own path.
    let history = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![{
            let mut proto = wa::HistorySyncMsg::default();
            proto.message = MessageField::some({
                let mut proto = wa::WebMessageInfo::default();
                proto.key = MessageField::some({
                    let mut proto = wa::MessageKey::default();
                    proto.id = Some("photo".into());
                    proto.from_me = Some(false);
                    proto
                });
                proto.message = MessageField::some({
                    let mut proto = wa::Message::default();
                    proto.image_message = MessageField::some({
                        let mut proto = wa::message::ImageMessage::default();
                        proto.mimetype = Some("image/jpeg".into());
                        proto.file_length = Some(10);
                        proto
                    });
                    proto
                });
                proto.message_timestamp = Some(100);
                proto
            });
            proto
        }];
        proto
    });
    worker.apply_history(
        ParsedHistory {
            chats: vec![history],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        false,
    );
    let stored = worker
        .archive
        .message(&chat, "photo")
        .expect("read")
        .expect("row");
    assert_eq!(
        stored
            .content
            .media()
            .and_then(|media| media.path.as_deref()),
        Some(downloaded.as_path()),
        "the file on the computer survives history sync"
    );
}

fn incoming(id: &str, timestamp: i64) -> Message {
    Message {
        from_me: false,
        sender: PEER.into(),
        status: Delivery::None,
        ..own_message(id, timestamp)
    }
}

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
fn unknown_or_disabled_account_privacy_never_permits_receipts() {
    use whatsapp_rust::wacore::iq::privacy::{
        PrivacyCategory, PrivacySetting, PrivacySettingsResponse, PrivacyValue,
    };
    let mut settings = PrivacySettingsResponse {
        settings: Vec::new(),
    };
    assert!(!account_allows_receipts(&settings));
    settings.settings.push(PrivacySetting {
        category: PrivacyCategory::ReadReceipts,
        value: PrivacyValue::None,
    });
    assert!(!account_allows_receipts(&settings));
    settings.settings[0].value = PrivacyValue::All;
    assert!(account_allows_receipts(&settings));
    settings.settings[0].value = PrivacyValue::None;
    assert!(
        !account_allows_receipts(&settings),
        "a phone privacy change takes effect without reconnecting"
    );
}

fn unread(worker: &Worker) -> u32 {
    worker.archive.chat(PEER).unwrap().unwrap().unread
}

fn history(unread: u32) -> ParsedHistory {
    ParsedHistory {
        chats: vec![parse_conversation({
            let mut proto = wa::Conversation::default();
            proto.id = PEER.into();
            proto.unread_count = Some(unread);
            proto.conversation_timestamp = Some(200);
            proto
        })],
        push_names: Vec::new(),
        lids: Vec::new(),
        stickers: Vec::new(),
    }
}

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
            .from_full_sync(true)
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
            .from_full_sync(true)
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
            .from_full_sync(true)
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
        .from_full_sync(true)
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

#[tokio::test]
async fn archive_sync_before_history_survives_replays() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let time = whatsapp_rust::wacore::time::now_utc();
    let archive = wa_events::ArchiveUpdate::builder()
        .jid(PEER.parse().unwrap())
        .timestamp(time)
        .from_full_sync(true)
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

#[tokio::test]
async fn pairing_qr_opens_linked_devices_from_a_phone_camera() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let qr = wa_events::PairingQrCode::builder()
        .code("ref,noise,identity,adv,0".into())
        .timeout(std::time::Duration::from_secs(20))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::PairingQrCode(qr)))
        .await;
    assert_eq!(
        worker.qr.as_deref(),
        Some("https://wa.me/settings/linked_devices#ref,noise,identity,adv,0")
    );
}

/// A spent QR-only link ends in a client the library shut down for good,
/// so the worker must ask for a fresh one: reconnecting the old client
/// left the linking screen on "Waiting for a code from WhatsApp…" forever.
#[tokio::test]
async fn spent_pairing_refs_start_a_fresh_client() {
    let (mut worker, _events, mut commands, _wa) = worker();
    worker.qr = Some("https://wa.me/settings/linked_devices#ref".into());
    worker
        .handle_wa_event(Arc::new(wa_events::Event::PairingQrCodesExhausted(
            wa_events::PairingQrCodesExhausted::builder()
                .disconnected(true)
                .build(),
        )))
        .await;
    assert!(worker.qr.is_none(), "the spent code stops being shown");
    assert!(
        matches!(commands.try_recv(), Ok(Command::Relink)),
        "a shut-down client needs a new one, not a reconnect"
    );
}

/// A live phone-number flow keeps the connection it shares with the QR
/// rotation: its code stays valid past the refs, so nothing restarts.
#[tokio::test]
async fn a_pair_code_outliving_the_refs_keeps_its_client() {
    let (mut worker, _events, mut commands, _wa) = worker();
    worker.pair_code = Some("FWAP1234".into());
    worker.pairing_phone = Some("15550001111".into());
    worker
        .handle_wa_event(Arc::new(wa_events::Event::PairingQrCodesExhausted(
            wa_events::PairingQrCodesExhausted::builder()
                .disconnected(false)
                .build(),
        )))
        .await;
    assert!(commands.try_recv().is_err(), "the pairing client stays");
    assert_eq!(worker.pair_code.as_deref(), Some("FWAP1234"));
}

/// A failed phone-number request after the QR refs were spent leaves
/// nothing on screen; the worker asks for a client that can show a code.
#[tokio::test]
async fn a_failed_pair_code_request_brings_the_qr_back() {
    let (mut worker, _events, mut commands, _wa) = worker();
    worker.pairing_phone = Some("15550001111".into());
    worker
        .handle_wa_event(Arc::new(wa_events::Event::PairingCodeError(
            wa_events::PairingCodeError::builder()
                .error("Synthetic refusal".into())
                .build(),
        )))
        .await;
    assert_eq!(worker.pairing_phone.as_deref(), None);
    assert!(matches!(commands.try_recv(), Ok(Command::Relink)));
}

/// Starting the bot for a fresh or freshly unlinked session must stay
/// unlinked until a QR code or pairing succeeds; emitting `Connecting`
/// flips `is_linked()` true and kicks the window onto an empty chat list
/// with no way to link WhatsApp.
#[tokio::test]
async fn unlinked_start_bot_stays_unlinked_and_ignores_disconnects() {
    let (mut worker, events, _commands, _wa) = worker();
    worker.start_bot().await;
    assert!(
        matches!(
            worker.status,
            LinkStatus::Unlinked {
                qr: None,
                pair_code: None,
                pairing_phone: None,
            }
        ),
        "fresh session must stay unlinked, got {:?}",
        worker.status
    );
    let links: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Link(status) => Some(status),
            _ => None,
        })
        .collect();
    assert!(
        !links
            .iter()
            .any(|status| matches!(status, LinkStatus::Connecting)),
        "fresh session must not emit Connecting before pairing: {links:?}"
    );

    worker
        .handle_wa_event(Arc::new(wa_events::Event::Disconnected(
            wa_events::Disconnected::builder()
                .reason(whatsapp_rust::wacore::net::DisconnectReason::StreamEnded)
                .build(),
        )))
        .await;
    assert!(
        matches!(worker.status, LinkStatus::Unlinked { .. }),
        "a disconnect before pairing must keep the login screen, got {:?}",
        worker.status
    );
    worker.stop_bot().await;
}

/// A session store that already holds a registered device starts in
/// `Connecting` so the user keeps access to their local archive while
/// reconnecting.
#[tokio::test]
async fn registered_session_start_bot_enters_connecting() {
    use whatsapp_rust::wacore::store::traits::DeviceStore as _;

    let (mut worker, _events, _commands, _wa) = worker();
    let path = worker.dirs.session_db();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let store = device_store::open(worker.locale, &path).await.unwrap();
    let mut device = store.load().await.unwrap().unwrap_or_default();
    device.pn = Some("15550001111@s.whatsapp.net".parse().unwrap());
    store.save(&device).await.unwrap();
    drop(store);

    worker.start_bot().await;
    assert!(
        matches!(worker.status, LinkStatus::Connecting),
        "registered session must enter Connecting, got {:?}",
        worker.status
    );
    worker.stop_bot().await;
}

/// After `on_logged_out`, restarting the bot must emit `LoggedOut` and
/// remain unlinked instead of jumping back to `Connecting`.
#[tokio::test]
async fn on_logged_out_stays_unlinked_after_restarting_bot() {
    let (mut worker, events, _commands, _wa) = worker();
    worker.status = LinkStatus::Connected;
    worker.on_logged_out().await;
    let links: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Link(status) => Some(status),
            _ => None,
        })
        .collect();
    assert!(
        links
            .iter()
            .any(|status| matches!(status, LinkStatus::LoggedOut)),
        "logout must emit LoggedOut: {links:?}"
    );
    assert!(
        !links
            .iter()
            .any(|status| matches!(status, LinkStatus::Connecting)),
        "logout restart must not emit Connecting: {links:?}"
    );
    assert!(
        matches!(
            worker.status,
            LinkStatus::Unlinked {
                qr: None,
                pair_code: None,
                pairing_phone: None,
            }
        ),
        "logout restart must end in Unlinked, got {:?}",
        worker.status
    );
    worker.stop_bot().await;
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
                .from_full_sync(true)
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
                .from_full_sync(false)
                .build(),
        )))
        .await;
    assert!(worker.link_previews_disabled);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::LinkPreviewsDisabled(true)))
    );
}

#[test]
fn an_unread_phone_setting_is_read_again_before_settings_decide() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.keep_chats_archived = true;
    // Stored by an earlier session, but unreadable at this one's start.
    worker.archive.set_unarchive_chats_at(true, 100).unwrap();
    worker.phone_unarchive_unread = true;
    assert!(
        !worker.keeps_chats_archived(),
        "the phone's stored setting decides"
    );
    assert!(!worker.phone_unarchive_unread);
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

#[test]
fn reading_without_blue_ticks_still_queues_private_sync_and_survives_history() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.store_message(incoming("b", 200), None, None);
    assert_eq!(unread(&worker), 2);
    worker.mark_read(PEER.into(), false);
    assert_eq!(unread(&worker), 0);
    assert_eq!(
        worker.archive.pending_reads().unwrap(),
        vec![(PEER.into(), 200)]
    );
    worker.apply_history(history(2), true);
    assert_eq!(
        unread(&worker),
        0,
        "stale history must not resurrect badges"
    );
    worker.store_message(incoming("late", 150), None, None);
    assert_eq!(unread(&worker), 0, "a delayed read message stays read");
    worker.store_message(incoming("new", 300), None, None);
    worker.apply_history(history(2), false);
    assert_eq!(
        unread(&worker),
        1,
        "paging old history preserves a new unread message"
    );
}

#[tokio::test]
async fn a_failed_read_sync_stays_queued_until_it_succeeds() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.mark_read(PEER.into(), false);
    let now = Instant::now();
    assert!(worker.read_sync.start(PEER, 100, now));
    worker
        .handle_command(Command::ReadSyncFinished {
            chat: PEER.into(),
            through: 100,
            success: false,
        })
        .await;
    assert_eq!(
        worker.archive.pending_reads().unwrap(),
        vec![(PEER.into(), 100)]
    );
    assert!(!worker.read_sync.ready(Instant::now()));
    assert!(!worker.read_sync.start("another-chat", 200, Instant::now()));
    // A new local read stays queued while the shared collection backs off.
    worker.store_message(incoming("b", 200), None, None);
    worker.mark_read(PEER.into(), false);
    assert!(
        worker
            .read_sync
            .start(PEER, 100, now + Duration::from_secs(31))
    );
    worker
        .handle_command(Command::ReadSyncFinished {
            chat: PEER.into(),
            through: 100,
            success: true,
        })
        .await;
    assert_eq!(
        worker.archive.pending_reads().unwrap(),
        vec![(PEER.into(), 200)]
    );
    assert!(worker.read_sync.start(PEER, 200, Instant::now()));
    worker
        .handle_command(Command::ReadSyncFinished {
            chat: PEER.into(),
            through: 200,
            success: true,
        })
        .await;
    assert!(worker.archive.pending_reads().unwrap().is_empty());
    assert!(worker.read_sync.ready(Instant::now()));
}

fn marked(worker: &Worker) -> bool {
    worker.archive.chat(PEER).unwrap().unwrap().marked_unread
}

async fn phone_marks(worker: &mut Worker, read: bool) {
    let event = wa_events::MarkChatAsReadUpdate::builder()
        .jid(PEER.parse().unwrap())
        .timestamp(whatsapp_rust::wacore::time::now_utc())
        .from_full_sync(false)
        .action(Box::new({
            let mut proto = wa::sync_action_value::MarkChatAsReadAction::default();
            proto.read = Some(read);
            proto.message_range = MessageField::none();
            proto
        }))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::MarkChatAsReadUpdate(event)))
        .await;
}

#[tokio::test]
async fn a_chat_marked_unread_on_the_phone_shows_the_empty_dot() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.mark_read(PEER.into(), false);
    phone_marks(&mut worker, false).await;
    assert!(marked(&worker));
    assert_eq!(unread(&worker), 0, "the phone's mark invents no count");
    assert!(
        worker.archive.pending_reads().unwrap().is_empty(),
        "the phone's newer mark replaces a read still waiting to go out"
    );
    phone_marks(&mut worker, true).await;
    assert!(!marked(&worker), "a read on the phone takes the mark off");
}

#[tokio::test]
async fn a_chat_marked_unread_here_reaches_the_phone_and_opening_it_reads_it() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.mark_read(PEER.into(), false);
    worker.archive.finish_read_sync(PEER, i64::MAX).unwrap();
    worker
        .handle_command(Command::MarkUnread(PEER.into()))
        .await;
    assert!(marked(&worker));
    let pending = worker.archive.pending_unreads().unwrap();
    assert_eq!(pending.len(), 1, "the mark waits for the phone");
    let (_, marked_at, through) = pending[0].clone();
    assert_eq!(through, 100, "the mark covers the latest message");
    assert!(
        worker
            .read_sync
            .start_unread(PEER, marked_at, Instant::now())
    );
    worker
        .handle_command(Command::UnreadSyncFinished {
            chat: PEER.into(),
            marked_at,
            success: true,
        })
        .await;
    assert!(worker.archive.pending_unreads().unwrap().is_empty());
    // Opening the chat reads it, and the read goes to the phone even
    // though no message was pending, since that clears the phone's mark.
    worker.mark_read(PEER.into(), false);
    assert!(!marked(&worker));
    assert_eq!(worker.archive.pending_reads().unwrap().len(), 1);
}

#[tokio::test]
async fn a_chat_with_unread_messages_is_not_marked_again() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    assert_eq!(unread(&worker), 1);
    worker
        .handle_command(Command::MarkUnread(PEER.into()))
        .await;
    assert!(!marked(&worker), "a counted chat already reads as unread");
    assert!(worker.archive.pending_unreads().unwrap().is_empty());
}

#[test]
fn a_history_snapshot_carries_the_phones_unread_mark() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let mut chunk = history(0);
    chunk.chats[0].marked_unread = Some(true);
    worker.apply_history(chunk, true);
    assert!(marked(&worker));
    assert_eq!(unread(&worker), 0);
}

#[test]
fn the_first_server_ack_restamps_our_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    // Our clock is ahead: the message was stamped 200 before the server answered.
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("mine", 200)
        },
        None,
        None,
    );
    let ack = |id: &str, class: &str, at: i64| {
        wa_events::ServerAck::builder()
            .id(id.to_owned())
            .class(class.to_owned())
            .timestamp(whatsapp_rust::wacore::time::from_secs(at).unwrap())
            .build()
    };
    let stamp =
        |worker: &Worker, id: &str| worker.archive.message(PEER, id).unwrap().unwrap().timestamp;
    worker.server_ack(&ack("mine", "message", 140));
    assert_eq!(stamp(&worker, "mine"), 140);
    // A resend is acked again, later; the first ack already placed it.
    worker.server_ack(&ack("mine", "message", 500));
    assert_eq!(stamp(&worker, "mine"), 140);
    // An ack for another kind of stanza never moves a message.
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("other", 300)
        },
        None,
        None,
    );
    worker.server_ack(&ack("other", "receipt", 90));
    assert_eq!(stamp(&worker, "other"), 300);
}

#[test]
fn an_ack_without_a_time_leaves_our_message_waiting_for_one() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("mine", 200)
        },
        None,
        None,
    );
    let untimed = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .build();
    worker.server_ack(&untimed);
    let timed = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .timestamp(whatsapp_rust::wacore::time::from_secs(140).unwrap())
        .build();
    worker.server_ack(&timed);
    assert_eq!(
        worker
            .archive
            .message(PEER, "mine")
            .unwrap()
            .unwrap()
            .timestamp,
        140
    );
}

#[test]
fn an_error_ack_leaves_our_message_at_its_time() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(
        Message {
            status: Delivery::Pending,
            ..own_message("mine", 200)
        },
        None,
        None,
    );
    let refused = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .timestamp(whatsapp_rust::wacore::time::from_secs(140).unwrap())
        .error("479".to_owned())
        .build();
    worker.server_ack(&refused);
    assert_eq!(
        worker
            .archive
            .message(PEER, "mine")
            .unwrap()
            .unwrap()
            .timestamp,
        200
    );
    // The refused ack did not drop the entry: a plain ack still places it.
    let timed = wa_events::ServerAck::builder()
        .id("mine".to_owned())
        .class("message".to_owned())
        .timestamp(whatsapp_rust::wacore::time::from_secs(140).unwrap())
        .build();
    worker.server_ack(&timed);
    assert_eq!(
        worker
            .archive
            .message(PEER, "mine")
            .unwrap()
            .unwrap()
            .timestamp,
        140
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

#[test]
fn replying_on_the_phone_reads_only_preceding_messages() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.store_message(incoming("old", 100), None, None);
    worker.store_message(incoming("new", 300), None, None);
    worker.store_message(
        Message {
            status: Delivery::Failed,
            ..own_message("failed", 400)
        },
        None,
        None,
    );
    assert_eq!(unread(&worker), 2, "a failed send does not read the chat");
    worker.store_message(own_message("reply", 200), None, None);
    assert_eq!(unread(&worker), 1);
    worker.store_message(own_message("reply2", 400), None, None);
    assert_eq!(unread(&worker), 0);
    worker.store_message(own_message("reply", 200), None, None);
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(400));
    while events.try_recv().is_ok() {}
    worker.store_message(incoming("late", 150), None, None);
    assert_eq!(unread(&worker), 0);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Incoming { notify: true, .. })),
        "a late message does not notify"
    );
}

#[test]
fn delayed_phone_receipts_preserve_newer_unread_messages() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.learn_lid("167650256810092", "4917663430455");
    worker.store_message(incoming("old", 100), None, None);
    worker.store_message(incoming("new", 300), None, None);
    worker.on_receipt(&receipt(PEER_LID, &["old"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 1);
    worker.on_receipt(&receipt(PEER_LID, &["unknown"], ReceiptType::ReadSelf));
    assert_eq!(
        unread(&worker),
        1,
        "an unknown receipt has no known read position"
    );
    worker.on_receipt(&receipt(PEER_LID, &["new"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
}

#[tokio::test]
async fn a_voice_message_played_here_or_on_the_phone_is_kept_as_heard() {
    let (mut worker, events, _inbox, _wa) = worker();
    let status =
        |worker: &Worker, id: &str| worker.archive.message(PEER, id).unwrap().unwrap().status;
    worker.store_message(incoming("phone", 100), None, None);
    worker.store_message(incoming("here", 200), None, None);
    worker.store_message(own_message("ours", 300), None, None);
    while events.try_recv().is_ok() {}

    worker.on_receipt(&receipt(PEER, &["phone"], ReceiptType::PlayedSelf));
    assert_eq!(status(&worker, "phone"), Delivery::Played);
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::MessageUpdated(message) if message.id == "phone"
    )));

    worker
        .handle_command(Command::MarkPlayed {
            chat: PEER.into(),
            message: "here".into(),
            sender: PEER.into(),
            receipts: false,
        })
        .await;
    assert_eq!(
        status(&worker, "here"),
        Delivery::Played,
        "heard here even without sending receipts"
    );

    worker.on_receipt(&receipt(PEER, &["ours"], ReceiptType::PlayedSelf));
    assert_eq!(
        status(&worker, "ours"),
        Delivery::Sent,
        "our own keeps its ticks"
    );

    // Offline, the phone's play can come before its message.
    worker.on_receipt(&receipt(PEER, &["early"], ReceiptType::PlayedSelf));
    worker.store_message(incoming("early", 400), None, None);
    assert_eq!(status(&worker, "early"), Delivery::Played);

    // A replay of the message does not undo it.
    worker.store_message(incoming("phone", 100), None, None);
    assert_eq!(status(&worker, "phone"), Delivery::Played);
}

#[test]
fn rapid_messages_keep_distinct_read_positions_within_the_same_second() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("first", 100), None, None);
    worker.mark_read(PEER.into(), false);
    worker.store_message(incoming("second", 100), None, None);
    worker.store_message(incoming("third", 100), None, None);
    assert_eq!(unread(&worker), 2);
    worker.on_receipt(&receipt(PEER, &["first"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 2);
    worker.on_receipt(&receipt(PEER, &["second"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 1);
    assert_eq!(
        worker.archive.unread_incoming(PEER, 1).unwrap(),
        vec![("third".into(), PEER.into())]
    );
    worker.on_receipt(&receipt(PEER, &["third"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
}

#[test]
fn live_read_self_and_played_self_emit_read_elsewhere() {
    let (mut worker, events, _inbox, _wa) = worker();
    worker.store_message(incoming("m1", 100), None, None);
    worker.store_message(incoming("m2", 200), None, None);
    worker.store_message(incoming("m3", 300), None, None);
    while events.try_recv().is_ok() {}

    worker.on_receipt(&receipt(PEER, &["m1"], ReceiptType::ReadSelf));
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::ReadElsewhere {
            chat,
            ids,
            read_through: Some(100),
        } if chat == PEER && ids == &vec!["m1".to_owned()]
    )));

    worker.on_receipt(&receipt(PEER, &["m2"], ReceiptType::PlayedSelf));
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::ReadElsewhere {
            chat,
            ids,
            read_through: Some(200),
        } if chat == PEER && ids == &vec!["m2".to_owned()]
    )));

    // Live receipts still cancel existing pending alerts during history sync.
    worker.set_syncing(true);
    worker.store_message(incoming("m_sync", 250), None, None);
    while events.try_recv().is_ok() {}
    worker.on_receipt(&receipt(PEER, &["m_sync"], ReceiptType::ReadSelf));
    let emitted: Vec<_> = events.try_iter().collect();
    assert!(emitted.iter().any(|event| matches!(
        event,
        Event::ReadElsewhere {
            chat,
            ids,
            read_through: Some(250),
        } if chat == PEER && ids == &vec!["m_sync".to_owned()]
    )));
    worker.set_syncing(false);

    let mut offline = receipt(PEER, &["m3"], ReceiptType::ReadSelf);
    offline.offline = true;
    worker.on_receipt(&offline);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ReadElsewhere { .. })),
        "offline receipts do not emit ReadElsewhere"
    );

    worker.on_receipt(&receipt("status@broadcast", &["s1"], ReceiptType::ReadSelf));
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ReadElsewhere { .. })),
        "status receipts stay out of ReadElsewhere"
    );

    worker.store_message(incoming("m4", 400), None, None);
    while events.try_recv().is_ok() {}
    worker.privacy_ready = false;
    worker.on_receipt(&receipt(PEER, &["m4"], ReceiptType::ReadSelf));
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ReadElsewhere { .. })),
        "privacy recovery holds ReadElsewhere back"
    );
}

#[test]
fn a_timer_protocol_timestamp_does_not_hide_a_later_delivered_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("before-timer", 100), None, None);
    let mut notice = incoming("cosmiczap-timer-setting", 400);
    notice.content = Content::DisappearingTimer { seconds: 86_400 };
    worker
        .archive
        .insert_message(&notice, None)
        .expect("timer notice");

    // A phone snapshot can carry the timestamp of a protocol-only timer
    // setting even though it reports no unread real messages.
    let mut snapshot = history(0);
    snapshot.chats[0].last_activity = 400;
    worker.apply_history(snapshot, true);
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(100));

    worker.store_message(incoming("late-delivery", 300), None, None);
    assert_eq!(
        unread(&worker),
        1,
        "the real message is newer than the read position"
    );
}

#[test]
fn a_chat_read_does_not_use_a_timer_notice_as_its_read_position() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("before-timer", 100), None, None);
    let mut notice = incoming("cosmiczap-timer-setting", 400);
    notice.content = Content::DisappearingTimer { seconds: 86_400 };
    worker
        .archive
        .insert_message(&notice, None)
        .expect("timer notice");

    worker.mark_read(PEER.into(), false);
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(100));

    worker.store_message(incoming("late-delivery", 300), None, None);
    assert_eq!(
        unread(&worker),
        1,
        "the real message is newer than the read position"
    );
}

#[test]
fn a_phone_history_snapshot_can_clear_stale_unread_counts() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("a", 100), None, None);
    worker.store_message(incoming("b", 200), None, None);
    worker.store_message(incoming("new", 300), None, None);
    worker.apply_history(history(0), true);
    assert_eq!(
        unread(&worker),
        1,
        "a read snapshot preserves later arrivals"
    );
    worker.apply_history(history(2), true);
    assert_eq!(
        unread(&worker),
        1,
        "older unread history cannot undo a read snapshot"
    );
}

#[tokio::test]
async fn phone_read_updates_cover_their_range_even_before_history_arrives() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let event = wa_events::MarkChatAsReadUpdate::builder()
        .jid(PEER.parse().unwrap())
        .timestamp(whatsapp_rust::wacore::time::now_utc())
        .from_full_sync(false)
        .action(Box::new({
            let mut proto = wa::sync_action_value::MarkChatAsReadAction::default();
            proto.read = Some(true);
            proto.message_range =
                MessageField::some(whatsapp_rust::message_range(200, None, Vec::new()));
            proto
        }))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::MarkChatAsReadUpdate(event)))
        .await;
    worker.apply_history(history(2), true);
    worker.store_message(incoming("late", 100), None, None);
    worker.store_message(incoming("new", 300), None, None);
    assert_eq!(unread(&worker), 1);
}

#[test]
fn a_read_receipt_from_the_peers_privacy_id_moves_our_messages() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "R").expect("chat");
    for (id, when) in [("A1", 100), ("A2", 200), ("A3", 300)] {
        worker
            .archive
            .insert_message(&own_message(id, when), None)
            .expect("stored");
    }
    worker.learn_lid("167650256810092", "4917663430455");
    worker.on_receipt(&receipt(PEER_LID, &["A2"], ReceiptType::Read));
    let status = |id: &str| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("row")
            .status
    };
    assert_eq!(status("A2"), Delivery::Read, "the named message");
    assert_eq!(status("A1"), Delivery::Read, "and everything before it");
    assert_eq!(status("A3"), Delivery::Sent, "not what came after");
}

#[test]
fn inactive_counts_as_delivered_and_sender_only_in_the_chat_with_ourselves() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "R").expect("chat");
    worker.archive.ensure_chat(ME, "Me").expect("chat");
    worker
        .archive
        .insert_message(&own_message("C1", 100), None)
        .expect("stored");
    let mut to_self = own_message("S1", 100);
    to_self.chat = ME.into();
    worker
        .archive
        .insert_message(&to_self, None)
        .expect("stored");
    worker.on_receipt(&receipt(PEER, &["C1"], ReceiptType::Inactive));
    assert_eq!(
        worker
            .archive
            .message(PEER, "C1")
            .expect("read")
            .expect("row")
            .status,
        Delivery::Delivered,
        "an inactive device still received it"
    );
    worker.on_receipt(&receipt(PEER, &["C1"], ReceiptType::Sender));
    assert_eq!(
        worker
            .archive
            .message(PEER, "C1")
            .expect("read")
            .expect("row")
            .status,
        Delivery::Delivered,
        "our own other device says nothing about the peer"
    );
    worker.on_receipt(&receipt(ME, &["S1"], ReceiptType::Sender));
    assert_eq!(
        worker
            .archive
            .message(ME, "S1")
            .expect("read")
            .expect("row")
            .status,
        Delivery::Read,
        "a message to ourselves is read once the phone has it"
    );
}

#[test]
fn a_delivery_receipt_from_the_phone_number_moves_only_the_named_message() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.archive.ensure_chat(PEER, "R").expect("chat");
    for (id, when) in [("B1", 100), ("B2", 200)] {
        worker
            .archive
            .insert_message(&own_message(id, when), None)
            .expect("stored");
    }
    worker.on_receipt(&receipt(PEER, &["B2"], ReceiptType::Delivered));
    let status = |id: &str| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("row")
            .status
    };
    assert_eq!(status("B2"), Delivery::Delivered);
    assert_eq!(status("B1"), Delivery::Sent);
}
#[test]
fn replies_keep_the_original_reference_on_the_wire_and_in_the_archive() {
    for chat in [PEER, "123-456@g.us"] {
        for sender in [ME, PEER, "987654321@lid"] {
            let (worker, _, _, _) = worker();
            worker.archive.ensure_chat(chat, "Fixture").unwrap();
            let source = Message {
                chat: chat.into(),
                sender: sender.into(),
                from_me: sender == ME,
                content: Content::text("Original fixture"),
                ..own_message("original", 100)
            };
            let original = wa::Message::text("Original fixture");
            worker
                .archive
                .insert_message(&source, Some(&original.encode_to_vec()))
                .unwrap();
            let (context, shown) = worker.quote(chat, Some("original")).unwrap().unwrap();
            let mut reply = outgoing_text("Reply fixture".into(), Some(context), &[]);
            apply_ephemeral_expiration(&mut reply, Some(86400));
            let raw = reply.encode_to_vec();
            let decoded = wa::Message::decode_from_slice(&raw).unwrap();
            let context = context_of(&decoded).unwrap();
            assert_eq!(context.stanza_id.as_deref(), Some("original"));
            assert_eq!(context.participant.as_deref(), Some(sender));
            assert_eq!(context.remote_jid, None);
            assert_eq!(
                context.quoted_message.as_option().unwrap().text_content(),
                Some("Original fixture")
            );
            assert_eq!(decoded.text_content(), Some("Reply fixture"));
            assert_eq!(worker.quoted_of(&decoded).unwrap().id, "original");
            let row = Message {
                chat: chat.into(),
                quoted: Some(shown),
                content: Content::text("Reply fixture"),
                ..own_message("reply", 101)
            };
            worker.archive.insert_message(&row, Some(&raw)).unwrap();
            let stored = worker.archive.message(chat, "reply").unwrap().unwrap();
            assert_eq!(stored.quoted.unwrap().id, "original");
            let restored = wa::Message::decode_from_slice(
                &worker.archive.raw(chat, "reply").unwrap().unwrap(),
            )
            .unwrap();
            assert_eq!(
                context_of(&restored).unwrap().stanza_id.as_deref(),
                Some("original")
            );
        }
    }
}

#[test]
fn explicit_replies_require_a_valid_original() {
    let (worker, _, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let unavailable = Err(Refusal::QuoteUnavailable);
    assert!(worker.quote(PEER, None).unwrap().is_none());
    assert_eq!(worker.quote(PEER, Some("")).map(|_| ()), unavailable);
    assert_eq!(worker.quote(PEER, Some("missing")).map(|_| ()), unavailable);
    // A row without its raw protobuf cannot be quoted, unless it is a
    // view-once message (`a_view_once_message_is_quoted_from_its_row`).
    let mut row = own_message("original", 100);
    worker.archive.insert_message(&row, None).unwrap();
    assert_eq!(
        worker.quote(PEER, Some("original")).map(|_| ()),
        unavailable
    );
    // Nor can an unreadable protobuf.
    worker.archive.insert_message(&row, Some(&[0xff])).unwrap();
    assert_eq!(
        worker.quote(PEER, Some("original")).map(|_| ()),
        unavailable
    );
    // A readable original is quoted.
    let original = wa::Message::text("old").encode_to_vec();
    worker
        .archive
        .insert_message(&row, Some(&original))
        .unwrap();
    assert!(worker.quote(PEER, Some("original")).unwrap().is_some());
    // A deleted original is not.
    row.content = Content::Revoked;
    worker
        .archive
        .insert_message(&row, Some(&original))
        .unwrap();
    assert_eq!(
        worker.quote(PEER, Some("original")).map(|_| ()),
        unavailable
    );
}

/// Every command that can send a reply, quoting `quoting` in `PEER`.
#[test]
fn private_reply_quotes_the_group_even_with_a_matching_dm_message_id() {
    let (worker, _, _, _) = worker();
    let group = "12345@g.us";
    worker.archive.ensure_chat(group, "Group fixture").unwrap();
    worker.archive.ensure_chat(PEER, "Sender fixture").unwrap();
    let mut original = own_message("original", 100);
    original.chat = group.into();
    original.sender = PEER.into();
    original.from_me = false;
    original.content = Content::text("Group original");
    worker
        .archive
        .insert_message(
            &original,
            Some(&wa::Message::text("Group original").encode_to_vec()),
        )
        .unwrap();
    worker
        .archive
        .insert_message(
            &own_message("original", 100),
            Some(&wa::Message::text("Unrelated DM").encode_to_vec()),
        )
        .unwrap();
    let target = crate::model::ReplyTarget {
        id: "original".into(),
        chat: Some(group.into()),
    };
    let (context, shown) = worker.quote_target(PEER, Some(&target)).unwrap().unwrap();
    assert_eq!(context.remote_jid.as_deref(), Some(group));
    assert_eq!(context.participant.as_deref(), Some(PEER));
    assert_eq!(context.stanza_id.as_deref(), Some("original"));
    assert_eq!(
        context.quoted_message.as_option().unwrap().text_content(),
        Some("Group original")
    );
    assert_eq!(shown.chat.as_deref(), Some(group));
    let mut reply = wa::Message::text("Private reply");
    attach_quote(&mut reply, Some((context, shown.clone()))).unwrap();
    assert_eq!(
        worker.quoted_of(&reply).unwrap().chat.as_deref(),
        Some(group)
    );
    let mut sent = own_message("private-reply", 101);
    sent.quoted = Some(shown.clone());
    worker
        .archive
        .insert_message(&sent, Some(&reply.encode_to_vec()))
        .unwrap();
    assert_eq!(
        worker
            .archive
            .message(PEER, "private-reply")
            .unwrap()
            .unwrap()
            .quoted,
        Some(shown)
    );
    assert_eq!(
        worker
            .quote_target("someone-else@s.whatsapp.net", Some(&target))
            .map(|_| ()),
        Err(Refusal::QuoteUnavailable)
    );
    original.content = Content::Revoked;
    worker.archive.insert_message(&original, None).unwrap();
    assert_eq!(
        worker.quote_target(PEER, Some(&target)).map(|_| ()),
        Err(Refusal::QuoteUnavailable)
    );
}

/// Checks that each send command returns the original group source with its refused private reply.
#[tokio::test]
async fn every_send_path_preserves_the_private_reply_source_when_refused() {
    let (mut worker, events, _commands, _wa) = worker();
    let group = "12345@g.us";
    worker.archive.ensure_chat(group, "Group fixture").unwrap();
    let mut original = own_message("original", 100);
    original.chat = group.into();
    original.sender = PEER.into();
    original.from_me = false;
    worker
        .archive
        .insert_message(
            &original,
            Some(&wa::Message::text("Original").encode_to_vec()),
        )
        .unwrap();
    for (id, reason) in [
        ("original", Refusal::Offline),
        ("missing", Refusal::QuoteUnavailable),
    ] {
        let target = crate::model::ReplyTarget {
            id: id.into(),
            chat: Some(group.into()),
        };
        for (command, unsent) in reply_sends(Some(target.clone())) {
            worker.handle_command(command).await;
            let refused: Vec<_> = events
                .try_iter()
                .filter(|event| matches!(event, Event::SendRefused { .. }))
                .collect();
            assert!(
                matches!(refused.as_slice(), [Event::SendRefused { chat, quoting: Some(quote), unsent: returned, reason: refusal }] if chat == PEER && quote == &target && returned == &unsent && refusal == &reason)
            );
        }
    }
}

#[tokio::test]
async fn view_once_file_refusals_preserve_the_choice_without_falling_back_to_normal_media() {
    let (mut worker, events, _commands, _wa) = worker();
    for (paths, documents, reason) in [
        (vec![PathBuf::from("photo.png")], false, Refusal::Offline),
        (
            vec![PathBuf::from("photo.png")],
            true,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("photo.png"), PathBuf::from("second.jpg")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("clip.mp4")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("photo.bmp")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (
            vec![PathBuf::from("photo.tiff")],
            false,
            Refusal::UnsupportedViewOnce,
        ),
        (Vec::new(), false, Refusal::UnsupportedViewOnce),
    ] {
        let caption = Some("Caption fixture".to_owned());
        worker
            .handle_command(Command::SendFiles {
                chat: PEER.into(),
                paths: paths.clone(),
                documents,
                view_once: true,
                caption: caption.clone(),
                mentions: vec![],
                quoting: None,
            })
            .await;
        let refused: Vec<_> = events
            .try_iter()
            .filter(|event| matches!(event, Event::SendRefused { .. }))
            .collect();
        let expected = Unsent::Files {
            paths,
            documents,
            view_once: true,
            caption,
        };
        assert!(matches!(refused.as_slice(),
                [Event::SendRefused { unsent, reason: actual, .. }]
                    if unsent == &expected && actual == &reason));
    }
    worker
        .handle_command(Command::SendImage {
            chat: PEER.into(),
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            view_once: true,
            caption: Some("Pasted fixture".into()),
            mentions: vec![],
            quoting: None,
        })
        .await;
    assert!(events.try_iter().any(|event| matches!(event,
            Event::SendRefused { unsent: Unsent::Image { view_once: true, caption: Some(caption), .. }, reason: Refusal::Offline, .. }
                if caption == "Pasted fixture")));
}

/// Enumerates synthetic send commands and matching unsent payloads with a shared quote target.
pub(super) fn reply_sends(quoting: Option<crate::model::ReplyTarget>) -> Vec<(Command, Unsent)> {
    let gif = Gif {
        id: "fixture-gif".into(),
        still: None,
        animated: None,
        animated_source: None,
        mp4: "https://example.invalid/fixture.mp4".into(),
        width: 2,
        height: 2,
    };
    vec![
        (
            Command::SendText {
                chat: PEER.into(),
                text: "Reply fixture".into(),
                quoting: quoting.clone(),
                mentions: Vec::new(),
                preview: None,
            },
            Unsent::Text("Reply fixture".into()),
        ),
        (
            Command::SendVoice {
                chat: PEER.into(),
                samples: vec![0.25; 8],
                quoting: quoting.clone(),
            },
            Unsent::Voice(vec![0.25; 8]),
        ),
        (
            Command::SendFiles {
                chat: PEER.into(),
                paths: vec!["/fixture/a.pdf".into(), "/fixture/b.png".into()],
                documents: false,
                view_once: false,
                caption: Some("Caption fixture".into()),
                mentions: Vec::new(),
                quoting: quoting.clone(),
            },
            Unsent::Files {
                paths: vec!["/fixture/a.pdf".into(), "/fixture/b.png".into()],
                documents: false,
                view_once: false,
                caption: Some("Caption fixture".into()),
            },
        ),
        (
            Command::SendFiles {
                chat: PEER.into(),
                paths: vec!["/fixture/c.png".into()],
                documents: true,
                view_once: false,
                caption: None,
                mentions: Vec::new(),
                quoting: quoting.clone(),
            },
            Unsent::Files {
                paths: vec!["/fixture/c.png".into()],
                documents: true,
                view_once: false,
                caption: None,
            },
        ),
        (
            Command::SendImage {
                chat: PEER.into(),
                width: 1,
                height: 1,
                rgba: vec![1, 2, 3, 4],
                view_once: false,
                caption: Some("Picture fixture".into()),
                mentions: Vec::new(),
                quoting: quoting.clone(),
            },
            Unsent::Image {
                width: 1,
                height: 1,
                rgba: vec![1, 2, 3, 4],
                view_once: false,
                caption: Some("Picture fixture".into()),
            },
        ),
        (
            Command::SendSticker {
                chat: PEER.into(),
                path: "/fixture/sticker.webp".into(),
                quoting: quoting.clone(),
            },
            Unsent::Sticker,
        ),
        (
            Command::StickerMade {
                result: Ok("/fixture/made-sticker.webp".into()),
                chat: Some(PEER.into()),
                quoting: quoting.clone(),
            },
            Unsent::Sticker,
        ),
        (
            Command::SendGif {
                chat: PEER.into(),
                gif,
                quoting,
            },
            Unsent::Gif,
        ),
    ]
}

/// A forced lookup asks WhatsApp even for a recent picture, while an
/// automatic one waits out the cache.
#[test]
fn a_forced_avatar_lookup_ignores_the_cache_age() {
    let hour = Duration::from_secs(60 * 60);
    assert!(
        !avatar_lookup_due(Some(hour), false),
        "an hour-old picture is still fresh"
    );
    assert!(
        avatar_lookup_due(Some(hour), true),
        "a forced lookup asks anyway"
    );
    assert!(
        avatar_lookup_due(Some(AVATAR_FRESH / 2), true),
        "a forced lookup is due at any age"
    );
    assert!(
        avatar_lookup_due(None, false),
        "an unknown age is looked up"
    );
}

/// A forced lookup waiting for the connection asks WhatsApp when the
/// retry runs, even with a cached copy an hour old.
#[test]
fn a_forced_avatar_lookup_keeps_its_intent_until_it_is_retried() {
    let (mut worker, _events, _, _) = worker();
    let path = worker.avatar_file(PEER, false);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"picture").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 60))
        .unwrap();
    worker.fetch_avatar(PEER.to_owned(), false, true);
    let pending = |worker: &Worker| {
        worker
            .pending_avatars
            .get(&(PEER.to_owned(), false))
            .copied()
    };
    assert!(
        pending(&worker).is_some_and(|pending| pending.force),
        "an offline forced lookup waits with its intent"
    );
    // The retry runs once the link is up. Still offline here, a lookup
    // that keeps the intent queues itself again instead of returning the
    // hour-old picture.
    worker.retry_pending_avatars();
    assert!(
        pending(&worker).is_some_and(|pending| pending.force),
        "the retry stays forced"
    );
}

/// Consecutive failures count toward the fallback, so the retry loop ends
/// with the cached picture instead of asking every tick.
#[tokio::test]
async fn a_picture_lookup_that_keeps_failing_stops_at_the_fallback() {
    let (mut worker, events, _, _) = worker();
    let path = worker.avatar_file(PEER, false);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"picture").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 60))
        .unwrap();
    let mut attempt = 0;
    for _ in 0..3 {
        worker
            .handle_command(Command::AvatarFailed {
                id: PEER.to_owned(),
                full: false,
                force: true,
                attempt,
            })
            .await;
        worker.retry_pending_avatars();
        attempt = worker
            .pending_avatars
            .get(&(PEER.to_owned(), false))
            .map_or(3, |pending| pending.attempts);
    }
    assert!(
        !worker
            .pending_avatars
            .contains_key(&(PEER.to_owned(), false)),
        "the fallback ends the retries"
    );
    let shown: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Avatar { path, .. } => Some(path),
            _ => None,
        })
        .collect();
    assert!(
        shown.contains(&Some(path)),
        "the cached picture is shown for the fallback"
    );
}

/// A downloaded picture is written only when its bytes changed; identical
/// bytes keep the file and refresh only its timestamp.
#[tokio::test]
async fn avatar_downloads_store_only_changed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("avatar.jpg");
    assert!(
        store_avatar(&path, b"first").await.unwrap(),
        "a missing file is new"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60 * 60))
        .unwrap();
    assert!(
        !store_avatar(&path, b"first").await.unwrap(),
        "the same bytes are unchanged"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    assert!(
        std::fs::metadata(&path)
            .unwrap()
            .modified()
            .unwrap()
            .elapsed()
            .unwrap()
            < Duration::from_secs(60),
        "the timestamp is refreshed"
    );
    assert!(
        store_avatar(&path, b"second").await.unwrap(),
        "different bytes changed"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
}

/// A picture past its freshness shows while it is looked up again, and
/// stays for a lookup that cannot run.
#[test]
fn an_old_avatar_shows_before_its_lookup() {
    let (mut worker, events, _, _) = worker();
    let path = worker.avatar_file(PEER, false);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"picture").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - AVATAR_FRESH * 2)
        .unwrap();
    worker.fetch_avatar(PEER.to_owned(), false, false);
    let shown: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Avatar { path, changed, .. } => Some((path, changed)),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        [(Some(path.clone()), false)],
        "the cached picture is shown unchanged"
    );
    // Offline: the lookup waits, and the picture is not taken back.
    assert!(
        worker
            .pending_avatars
            .contains_key(&(PEER.to_owned(), false))
    );
    // An empty file says there is no picture, old or not.
    std::fs::write(&path, b"").unwrap();
    assert_eq!(last_avatar(&path), None);
}

/// View-once messages are archived without their raw protobuf (#563).
#[test]
fn a_view_once_message_is_quoted_from_its_row() {
    use crate::model::OnceMedia;
    let (worker, _, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    for (id, once, summary) in [
        ("photo", Some(OnceMedia::Photo), "View once photo"),
        ("video", Some(OnceMedia::Video), "View once video"),
        ("voice", Some(OnceMedia::Voice), "View once voice message"),
        ("bare", None, "View once message"),
    ] {
        let mut row = own_message(id, 100);
        row.content = Content::PhoneOnly {
            view_once: true,
            live_location: false,
            once,
        };
        worker.archive.insert_message(&row, None).unwrap();
        let (context, shown) = worker.quote(PEER, Some(id)).unwrap().unwrap();
        assert_eq!(context.stanza_id.as_deref(), Some(id));
        assert_eq!(shown.id, id);
        assert_eq!(shown.summary, summary);
        let quoted = context.quoted_message.as_option().expect("a quoted body");
        assert!(quoted.is_view_once(), "{id}");
        let inner = quoted
            .view_once_message_v2
            .as_option()
            .and_then(|wrapper| wrapper.message.as_option())
            .expect("the wrapped kind");
        assert_eq!(
            inner.video_message.is_set(),
            once == Some(OnceMedia::Video),
            "{id}"
        );
        assert_eq!(
            inner.audio_message.is_set(),
            once == Some(OnceMedia::Voice),
            "{id}"
        );
    }
    // Another placeholder without a protobuf stays refused.
    let mut row = own_message("phone-only", 100);
    row.content = Content::PhoneOnly {
        view_once: false,
        live_location: false,
        once: None,
    };
    worker.archive.insert_message(&row, None).unwrap();
    assert_eq!(
        worker.quote(PEER, Some("phone-only")).map(|_| ()),
        Err(Refusal::QuoteUnavailable)
    );
}

/// Checks that every send path refuses missing originals instead of sending an unquoted reply.
#[tokio::test]
async fn every_send_path_refuses_a_reply_it_cannot_quote() {
    let (mut worker, events, _commands, _wa) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    // Stored without its raw protobuf, so it cannot be quoted.
    worker
        .archive
        .insert_message(&own_message("bare", 100), None)
        .unwrap();
    let original = wa::Message::text("hi").encode_to_vec();
    worker
        .archive
        .insert_message(&own_message("original", 101), Some(&original))
        .unwrap();
    let before = worker.archive.messages(PEER, None, 100).unwrap().len();
    for (quoting, reason) in [
        (Some("missing"), Refusal::QuoteUnavailable),
        (Some("bare"), Refusal::QuoteUnavailable),
        // A quotable reply gets past the check and then meets the missing
        // connection: the worker has no client.
        (Some("original"), Refusal::Offline),
        (None, Refusal::Offline),
    ] {
        for (command, unsent) in reply_sends(quoting.map(crate::model::ReplyTarget::from)) {
            let label = format!("{command:?}");
            worker.handle_command(command).await;
            let refused: Vec<_> = events
                .try_iter()
                .filter(|event| matches!(event, Event::SendRefused { .. }))
                .collect();
            assert!(
                matches!(
                    refused.as_slice(),
                    [Event::SendRefused { chat, quoting: q, unsent: u, reason: r }]
                        if chat == PEER && q.as_deref() == quoting && *u == unsent && *r == reason
                ),
                "{label} with {quoting:?}: {refused:?}"
            );
        }
    }
    // Nothing reached the archive, so nothing went out unquoted.
    assert_eq!(
        worker.archive.messages(PEER, None, 100).unwrap().len(),
        before
    );
}

#[tokio::test]
async fn every_send_path_refuses_while_the_client_is_not_connected() {
    let (mut worker, events, _commands, _wa) = worker();
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        directory.path().join("session.db").to_str().unwrap(),
    )
    .await
    .unwrap();
    // Build only, never run: the handle exists, as it does between a
    // dropped connection and the reconnect, but nothing is connected.
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    worker.client = Some(bot.client());
    assert!(!worker.client.as_ref().unwrap().is_socket_connected());
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let original = wa::Message::text("hi").encode_to_vec();
    worker
        .archive
        .insert_message(&own_message("original", 100), Some(&original))
        .unwrap();
    let before = worker.archive.messages(PEER, None, 100).unwrap().len();
    for quoting in [None, Some("original")] {
        for (command, unsent) in reply_sends(quoting.map(Into::into)) {
            let label = format!("{command:?}");
            worker.handle_command(command).await;
            let refused: Vec<_> = events
                .try_iter()
                .filter(|event| matches!(event, Event::SendRefused { .. }))
                .collect();
            assert!(
                matches!(
                    refused.as_slice(),
                    [Event::SendRefused { chat, quoting: q, unsent: u, reason: Refusal::Offline }]
                        if chat == PEER && q.as_deref() == quoting && *u == unsent
                ),
                "{label} with {quoting:?}: {refused:?}"
            );
        }
    }
    worker
        .handle_command(Command::Forward {
            from_chat: PEER.into(),
            messages: vec!["original".into()],
            to_chats: vec![PEER.into()],
        })
        .await;
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Error(_)))
    );
    // Nothing was filed, so no bubble turned into a failed send.
    assert_eq!(
        worker.archive.messages(PEER, None, 100).unwrap().len(),
        before
    );
}

#[test]
fn attachments_carry_the_quote_alongside_their_mentions() {
    let (worker, _, _, _) = worker();
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let original = wa::Message::text("Original fixture").encode_to_vec();
    worker
        .archive
        .insert_message(&own_message("original", 100), Some(&original))
        .unwrap();
    let attachments = [
        {
            let mut proto = wa::Message::default();
            proto.image_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.video_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.document_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.audio_message = MessageField::some(Default::default());
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.sticker_message = MessageField::some(Default::default());
            proto
        },
    ];
    for mut message in attachments {
        let quote = worker.quote(PEER, Some("original")).unwrap();
        let shown = attach_quote(&mut message, quote).unwrap().unwrap();
        assert_eq!(shown.id, "original");
        add_mentions(&mut message, &[PEER.to_owned()]);
        let decoded = wa::Message::decode_from_slice(&message.encode_to_vec()).unwrap();
        let context = context_of(&decoded).unwrap();
        assert_eq!(
            context.stanza_id.as_deref(),
            Some("original"),
            "{decoded:?}"
        );
        assert_eq!(context.mentioned_jid, vec![PEER.to_owned()]);
        assert_eq!(worker.quoted_of(&decoded).unwrap().id, "original");
    }
    // Without a reply, mentions alone still attach, and nothing is quoted.
    let mut plain = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some(Default::default());
        proto
    };
    assert!(attach_quote(&mut plain, None).unwrap().is_none());
    add_mentions(&mut plain, &[PEER.to_owned()]);
    let context = context_of(&plain).unwrap();
    assert_eq!(context.stanza_id, None);
    assert_eq!(context.mentioned_jid, vec![PEER.to_owned()]);
}

/// A reaction from `sender` in the direct chat with [`PEER`], sent at
/// `sent_at` milliseconds; an empty emoji removes it.
fn react_to(worker: &mut Worker, target: &str, sender: &str, emoji: &str, sent_at: i64) {
    let raw = {
        let mut proto = wa::Message::default();
        proto.reaction_message = MessageField::some({
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some(target.into());
                proto
            });
            proto.text = Some(emoji.into());
            proto.sender_timestamp_ms = Some(sent_at);
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: sender.parse().unwrap(),
            is_from_me: sender == ME,
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(sent_at / 1000).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
}

fn reactions(worker: &Worker, id: &str) -> Vec<(String, String)> {
    worker
        .archive
        .message(PEER, id)
        .unwrap()
        .expect("message")
        .reactions
        .into_iter()
        .map(|reaction| (reaction.sender, reaction.emoji))
        .collect()
}

#[test]
fn the_phones_read_waits_for_a_message_filed_after_it() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.on_receipt(&receipt(PEER, &["early"], ReceiptType::ReadSelf));
    worker.store_message(incoming("early", 100), None, None);
    assert_eq!(unread(&worker), 0, "the phone had read it");
    worker.store_message(incoming("later", 200), None, None);
    assert_eq!(unread(&worker), 1, "the read covers only its message");
    // The ordinary order still works.
    worker.on_receipt(&receipt(PEER, &["later"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
}

#[test]
fn the_phones_read_waits_for_a_message_from_history() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.store_message(incoming("new", 300), None, None);
    worker.on_receipt(&receipt(PEER, &["old"], ReceiptType::ReadSelf));
    let parsed = parse_conversation({
        let mut proto = wa::Conversation::default();
        proto.id = PEER.into();
        proto.messages = vec![history_entry(
            PEER,
            "old",
            false,
            None,
            {
                let mut proto = wa::Message::default();
                proto.conversation = Some("hi".into());
                proto
            },
            Vec::new(),
            None,
        )];
        proto
    });
    worker.apply_history(
        ParsedHistory {
            chats: vec![parsed],
            push_names: Vec::new(),
            lids: Vec::new(),
            stickers: Vec::new(),
        },
        true,
    );
    assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(100));
    assert_eq!(unread(&worker), 1, "the newer message stays unread");
}

#[test]
fn an_early_read_under_a_privacy_id_follows_its_phone_number() {
    let (mut worker, _events, _inbox, _wa) = worker();
    // Filed under the phone number, read under the unmapped privacy id.
    worker.store_message(incoming("filed", 100), None, None);
    worker.on_receipt(&receipt(
        PEER_LID,
        &["filed", "later"],
        ReceiptType::ReadSelf,
    ));
    assert_eq!(unread(&worker), 1);
    worker.learn_lid("167650256810092", "4917663430455");
    assert_eq!(unread(&worker), 0, "the mapping applies the waiting read");
    worker.store_message(incoming("later", 200), None, None);
    assert_eq!(unread(&worker), 0, "and keeps the other one waiting");
}

/// #276: offline, the phone read a message, reacted to it and marked the
/// chat unread. The read and the mark reach us before the message.
#[tokio::test]
async fn an_early_read_does_not_undo_the_phones_later_unread_mark() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.on_receipt(&receipt(PEER, &["m"], ReceiptType::ReadSelf));
    react_to(&mut worker, "m", ME, "👍", 150_000);
    phone_marks(&mut worker, false).await;
    worker.store_message(incoming("m", 100), None, None);
    assert_eq!(unread(&worker), 0);
    assert!(marked(&worker), "the phone's mark stays, as on the phone");
    assert_eq!(reactions(&worker, "m"), [(ME.into(), "👍".into())]);

    // Filed first, with the read arriving after the mark.
    let (mut worker, _events, _inbox, _wa) = self::worker();
    worker.store_message(incoming("m", 100), None, None);
    phone_marks(&mut worker, false).await;
    worker.on_receipt(&receipt(PEER, &["m"], ReceiptType::ReadSelf));
    assert_eq!(unread(&worker), 0);
    assert!(marked(&worker), "a late read leaves the mark");
    // And a read on the phone after the mark takes it off.
    phone_marks(&mut worker, true).await;
    assert!(!marked(&worker));
}

#[test]
fn reactions_wait_for_their_message_and_the_newest_wins() {
    let (mut worker, events, _inbox, _wa) = worker();
    let other = "12025550999@s.whatsapp.net";
    react_to(&mut worker, "photo", PEER, "👍", 2_000);
    react_to(&mut worker, "photo", PEER, "", 3_000);
    react_to(&mut worker, "photo", PEER, "❤️", 1_000);
    react_to(&mut worker, "photo", ME, "😂", 2_000);
    react_to(&mut worker, "photo", other, "🔥", 2_000);
    react_to(&mut worker, "photo", other, "🎉", 4_000);
    while events.try_recv().is_ok() {}
    worker.store_message(incoming("photo", 1), None, None);
    let mut got = reactions(&worker, "photo");
    got.sort();
    let mut want = vec![
        (ME.to_owned(), "😂".to_owned()),
        (other.into(), "🎉".into()),
    ];
    want.sort();
    assert_eq!(got, want, "the removal was newer than both of the peer's");
    let shown = events.try_iter().any(|event| {
        matches!(event, Event::Messages { messages, .. }
                if messages.iter().any(|message| message.reactions.len() == 2))
    });
    assert!(shown, "the filed message carries its reactions");
    // After the message, a reaction applies at once, and so does removal.
    react_to(&mut worker, "photo", PEER, "🙏", 5_000);
    react_to(&mut worker, "photo", ME, "", 5_000);
    let mut got = reactions(&worker, "photo");
    got.sort();
    let mut want = vec![
        (PEER.to_owned(), "🙏".to_owned()),
        (other.into(), "🎉".into()),
    ];
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn an_early_reaction_under_a_privacy_id_reaches_the_phone_number_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let raw = {
        let mut proto = wa::Message::default();
        proto.reaction_message = MessageField::some({
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER_LID.into());
                proto.from_me = Some(false);
                proto.id = Some("m".into());
                proto
            });
            proto.text = Some("👍".into());
            proto.sender_timestamp_ms = Some(1_000);
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER_LID.parse().unwrap(),
            sender: PEER_LID.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(1).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    worker.learn_lid("167650256810092", "4917663430455");
    worker.store_message(incoming("m", 1), None, None);
    assert_eq!(reactions(&worker, "m"), [(PEER.into(), "👍".into())]);
}

#[test]
fn an_encrypted_reaction_waits_for_the_secret_of_its_message() {
    let secret = [0x42u8; 32];
    let reactor = "12025550999@s.whatsapp.net";
    let (payload, iv) = whatsapp_rust::wacore::reaction::encrypt_reaction_with_secret(
        "🏆",
        1_700_000_000_123,
        &secret,
        "photo",
        PEER,
        reactor,
    )
    .expect("encrypt");
    let (mut worker, _events, _inbox, _wa) = worker();
    let raw = {
        let mut proto = wa::Message::default();
        proto.enc_reaction_message = MessageField::some({
            let mut proto = wa::message::EncReactionMessage::default();
            proto.target_message_key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(PEER.into());
                proto.from_me = Some(false);
                proto.id = Some("photo".into());
                proto.participant = Some(PEER.into());
                proto
            });
            proto.enc_payload = Some(payload);
            proto.enc_iv = Some(iv.to_vec());
            proto
        });
        proto
    };
    let info = MessageInfo {
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: reactor.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(20).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(raw), &info);
    let parent = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("caption".into());
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(secret.to_vec());
            proto
        });
        proto
    };
    worker.store_message(incoming("photo", 10), Some(parent.encode_to_vec()), None);
    assert_eq!(reactions(&worker, "photo"), [(reactor.into(), "🏆".into())]);
}

/// A contact's broadcast list; the contact is `PEER`, known by `PEER_LID`.
const LIST: &str = "1234567890@broadcast";

/// A message addressed to `LIST`, the way whatsapp-rust reports one: the
/// list as the chat and its owner as the participant.
fn list_info(id: &str, timestamp: i64) -> MessageInfo {
    MessageInfo {
        id: id.into(),
        source: MessageSource {
            chat: LIST.parse().unwrap(),
            sender: PEER_LID.parse().unwrap(),
            is_group: true,
            sender_alt: Some(PEER.parse().unwrap()),
            broadcast_list_owner: Some(PEER_LID.parse().unwrap()),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(timestamp).unwrap(),
        ..Default::default()
    }
}

fn list_protocol(kind: wa::message::protocol_message::Type, target: &str) -> wa::Message {
    let mut proto = wa::Message::default();
    proto.protocol_message = MessageField::some({
        let mut proto = wa::message::ProtocolMessage::default();
        proto.r#type = Some(kind);
        proto.key = MessageField::some({
            let mut proto = wa::MessageKey::default();
            proto.remote_jid = Some(LIST.into());
            proto.from_me = Some(false);
            proto.id = Some(target.into());
            proto.participant = Some(PEER_LID.into());
            proto
        });
        if kind == wa::message::protocol_message::Type::MESSAGE_EDIT {
            proto.edited_message = MessageField::some(wa::Message::text("Edited fixture"));
        }
        proto
    });
    proto
}

fn broadcast_chats(worker: &Worker) -> Vec<String> {
    let mut chats: Vec<String> = worker
        .archive
        .chats()
        .unwrap()
        .into_iter()
        .map(|chat| chat.id)
        .filter(|id| id.ends_with("@broadcast"))
        .collect();
    chats.sort();
    chats
}

#[test]
fn a_broadcast_list_message_lands_in_the_senders_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    // The list's disappearing timer is not the chat's.
    let mut message = wa::Message::text("Hello fixture");
    assert!(message.set_ephemeral_expiration(86_400));
    worker.ingest(&Arc::new(message), &list_info("m", 100));
    let row = worker.archive.message(PEER, "m").unwrap().expect("filed");
    assert_eq!(row.sender, PEER);
    assert!(!row.from_me);
    assert!(worker.archive.message(LIST, "m").unwrap().is_none());
    assert!(broadcast_chats(&worker).is_empty(), "no list chat is made");
    let chat = worker.archive.chat(PEER).unwrap().expect("the 1:1 chat");
    assert_eq!(chat.kind, ChatKind::Direct);
    assert!(chat.can_send(), "the chat with the sender is not read-only");
    assert_eq!(chat.unread, 1);
    assert_eq!(chat.ephemeral_expiration, None);
    assert_eq!(
        worker.archive.broadcast_list(PEER, "m").unwrap().as_deref(),
        Some(LIST)
    );
}

#[test]
fn edits_and_revokes_of_a_broadcast_list_message_reach_its_row() {
    use wa::message::protocol_message::Type;
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &list_info("m", 100),
    );
    worker.ingest(
        &Arc::new(list_protocol(Type::MESSAGE_EDIT, "m")),
        &list_info("edit", 110),
    );
    let row = worker.archive.message(PEER, "m").unwrap().unwrap();
    assert!(row.edited);
    assert_eq!(row.content, Content::text("Edited fixture"));
    worker.ingest(
        &Arc::new(list_protocol(Type::REVOKE, "m")),
        &list_info("revoke", 120),
    );
    let row = worker.archive.message(PEER, "m").unwrap().unwrap();
    assert_eq!(row.content, Content::Revoked);
    assert!(broadcast_chats(&worker).is_empty());
}

#[test]
fn an_unreadable_broadcast_list_message_waits_in_the_senders_chat() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.ingest_undecryptable(
        &list_info("m", 100),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    assert!(
        worker
            .archive
            .message(PEER, "m")
            .unwrap()
            .unwrap()
            .content
            .is_placeholder()
    );
    assert!(broadcast_chats(&worker).is_empty());
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &list_info("m", 100),
    );
    assert_eq!(
        worker.archive.message(PEER, "m").unwrap().unwrap().content,
        Content::text("Hello fixture")
    );
}

#[test]
fn our_phones_read_of_a_broadcast_list_message_reads_the_senders_chat() {
    for read_first in [false, true] {
        let (mut worker, _events, _inbox, _wa) = worker();
        let read = receipt(LIST, &["m"], ReceiptType::ReadSelf);
        if read_first {
            // Offline, the read can come before its message.
            worker.on_receipt(&read);
        }
        worker.ingest(
            &Arc::new(wa::Message::text("Hello fixture")),
            &list_info("m", 100),
        );
        if !read_first {
            assert_eq!(worker.archive.chat(PEER).unwrap().unwrap().unread, 1);
            worker.on_receipt(&read);
        }
        assert_eq!(
            worker.archive.chat(PEER).unwrap().unwrap().unread,
            0,
            "read first: {read_first}"
        );
        assert_eq!(worker.archive.read_through(PEER).unwrap(), Some(100));
        assert!(broadcast_chats(&worker).is_empty());
    }
}

#[test]
fn our_own_broadcast_list_messages_stay_under_the_list() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let info = MessageInfo {
        id: "ours".into(),
        source: MessageSource {
            chat: LIST.parse().unwrap(),
            sender: ME.parse().unwrap(),
            is_from_me: true,
            is_group: true,
            broadcast_list_owner: Some(ME.parse().unwrap()),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(100).unwrap(),
        ..Default::default()
    };
    worker.ingest(&Arc::new(wa::Message::text("Hello fixture")), &info);
    assert!(
        worker
            .archive
            .message(LIST, "ours")
            .unwrap()
            .unwrap()
            .from_me
    );
    assert!(
        worker
            .archive
            .broadcast_list(LIST, "ours")
            .unwrap()
            .is_none()
    );
}

#[test]
fn read_receipts_for_broadcast_list_messages_go_to_the_list_with_their_sender() {
    let list = Some(LIST.to_owned());
    let direct = read_receipt_batches(
        false,
        vec![
            ("a".into(), PEER.into(), None),
            ("b".into(), PEER.into(), list.clone()),
            ("c".into(), PEER.into(), None),
        ],
    );
    assert_eq!(
        direct.into_iter().collect::<Vec<_>>(),
        vec![
            ((None, None), vec!["a".to_owned(), "c".to_owned()]),
            ((list, Some(PEER.to_owned())), vec!["b".to_owned()]),
        ]
    );
    let group = read_receipt_batches(true, vec![("g".into(), PEER.into(), None)]);
    assert_eq!(
        group.into_iter().collect::<Vec<_>>(),
        vec![((None, Some(PEER.to_owned())), vec!["g".to_owned()])]
    );
}

#[test]
fn older_broadcast_list_chats_move_into_the_senders_chats_once() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.learn_lid("167650256810092", "4917663430455");
    let other_list = "222@broadcast";
    let ours = "333@broadcast";
    let status = "status@broadcast";
    let received = |chat: &str, id: &str, timestamp: i64, sender: &str| Message {
        sender: sender.into(),
        ..crate::archive::tests::message(chat, id, timestamp, false)
    };
    // What earlier versions filed: one list from the contact, under
    // their privacy id, with a reaction, a star and one unread message.
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker
        .archive
        .insert_message(&received(LIST, "a", 100, PEER_LID), None)
        .unwrap();
    worker
        .archive
        .insert_message(&received(LIST, "b", 200, PEER_LID), None)
        .unwrap();
    worker
        .archive
        .set_reaction(LIST, "a", PEER, false, "\u{1f44d}")
        .unwrap();
    worker
        .archive
        .set_star(LIST, "a", true, 300, false)
        .unwrap();
    worker.archive.bump_unread(LIST).unwrap();
    // The contact's own chat, already holding an older message.
    worker.store_message(incoming("old", 50), None, None);
    worker.mark_read(PEER.into(), false);
    // A list of another contact, never known under a privacy id.
    let stranger = "12025550123@s.whatsapp.net";
    worker.archive.ensure_chat(other_list, "~Stranger").unwrap();
    worker
        .archive
        .insert_message(&received(other_list, "s", 150, stranger), None)
        .unwrap();
    // A list we send to, a locked list and status posts: all stay.
    let locked = "444@broadcast";
    worker.archive.ensure_chat(locked, "444").unwrap();
    worker.archive.set_locked(locked, true).unwrap();
    worker
        .archive
        .insert_message(&received(locked, "secret", 100, PEER), None)
        .unwrap();
    worker.archive.ensure_chat(ours, "333").unwrap();
    worker
        .archive
        .insert_message(&received(ours, "reply", 100, PEER), None)
        .unwrap();
    worker
        .archive
        .insert_message(
            &crate::archive::tests::message(ours, "sent", 90, true),
            None,
        )
        .unwrap();
    worker.archive.ensure_chat(status, "Status").unwrap();
    worker
        .archive
        .insert_message(&received(status, "post", 100, PEER), None)
        .unwrap();

    worker.adopt_broadcast_lists();

    assert_eq!(
        broadcast_chats(&worker),
        vec![ours.to_owned(), locked.to_owned(), status.to_owned()]
    );
    assert!(worker.archive.message(locked, "secret").unwrap().is_some());
    assert!(worker.archive.message(ours, "sent").unwrap().is_some());
    assert!(worker.archive.message(ours, "reply").unwrap().is_some());
    assert!(worker.archive.message(status, "post").unwrap().is_some());
    let a = worker.archive.message(PEER, "a").unwrap().expect("moved");
    assert_eq!(
        (a.sender.as_str(), a.timestamp, a.from_me),
        (PEER, 100, false)
    );
    assert_eq!(a.reactions.len(), 1);
    assert!(worker.archive.message(PEER, "b").unwrap().is_some());
    assert!(worker.archive.message(PEER, "old").unwrap().is_some());
    assert_eq!(
        worker.archive.broadcast_list(PEER, "a").unwrap().as_deref(),
        Some(LIST)
    );
    assert_eq!(
        worker
            .archive
            .starred(10)
            .unwrap()
            .into_iter()
            .map(|star| (star.message.chat, star.message.id))
            .collect::<Vec<_>>(),
        vec![(PEER.to_owned(), "a".to_owned())]
    );
    let chat = worker.archive.chat(PEER).unwrap().unwrap();
    assert_eq!((chat.unread, chat.last_activity), (1, 200));
    let made = worker.archive.chat(stranger).unwrap().expect("created");
    assert_eq!(made.kind, ChatKind::Direct);
    assert_eq!(made.name, worker.chat_name(stranger, None));
    assert!(worker.archive.message(stranger, "s").unwrap().is_some());

    // Once done, it is not done again, and doing it again changes nothing.
    let moves = vec![(PEER.to_owned(), PEER.to_owned(), String::new())];
    for list in [ours, LIST] {
        assert_eq!(
            worker.archive.adopt_broadcast_list(list, &moves).unwrap(),
            crate::archive::Adopted::default()
        );
    }
    worker.adopt_broadcast_lists();
    assert_eq!(
        worker.archive.received_broadcast_lists().unwrap(),
        Vec::new()
    );
    assert_eq!(worker.archive.chat(PEER).unwrap().unwrap().unread, 1);
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 3);
}

/// A received message from `sender`, filed under `chat`.
fn received_from(chat: &str, id: &str, timestamp: i64, sender: &str) -> Message {
    Message {
        sender: sender.into(),
        ..crate::archive::tests::message(chat, id, timestamp, false)
    }
}

/// One list holding the contact's messages under both their privacy id
/// and their phone number counts its unread message once.
#[test]
fn a_list_with_a_privacy_id_and_a_phone_number_counts_unread_once() {
    let (mut worker, _e, _i, _w) = worker();
    worker.learn_lid("167650256810092", "4917663430455");
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker
        .archive
        .insert_message(&received_from(LIST, "a", 100, PEER), None)
        .unwrap();
    worker
        .archive
        .insert_message(&received_from(LIST, "b", 200, PEER_LID), None)
        .unwrap();
    worker.archive.bump_unread(LIST).unwrap();
    worker.adopt_broadcast_lists();
    assert_eq!(
        worker.archive.chat(PEER).unwrap().unwrap().unread,
        1,
        "counted once"
    );
}

/// The contact's chat already holds the message, from history, without
/// the photo the list's copy downloaded.
#[test]
fn a_moved_message_keeps_the_photo_the_list_copy_downloaded() {
    let (mut worker, _e, _i, _w) = worker();
    let image = Content::Image {
        motion: None,
        caption: None,
        media: media(Some(&"image/jpeg".to_owned()), Some(10), None, None),
    };
    let mut listed = received_from(LIST, "m", 100, PEER);
    listed.content = image.clone();
    worker.archive.ensure_chat(LIST, "x").unwrap();
    worker.archive.insert_message(&listed, None).unwrap();
    worker
        .archive
        .set_media_path(LIST, "m", std::path::Path::new("C:/x/photo.jpg"))
        .unwrap();
    let mut history = incoming("m", 100);
    history.content = image;
    worker.archive.ensure_chat(PEER, "p").unwrap();
    worker.archive.insert_message(&history, None).unwrap();
    worker.adopt_broadcast_lists();
    let row = worker.archive.message(PEER, "m").unwrap().unwrap();
    assert!(
        matches!(&row.content, Content::Image { media, .. } if media.path.is_some()),
        "the downloaded photo is kept: {:?}",
        row.content
    );
}

#[test]
fn a_deletion_for_everyone_on_the_list_copy_stands_in_the_senders_chat() {
    let (mut worker, _e, _i, _w) = worker();
    let mut listed = received_from(LIST, "m", 100, PEER);
    listed.content = Content::Revoked;
    worker.archive.ensure_chat(LIST, "x").unwrap();
    worker.archive.insert_message(&listed, None).unwrap();
    worker.archive.ensure_chat(PEER, "p").unwrap();
    worker
        .archive
        .insert_message(&incoming("m", 100), None)
        .unwrap();
    worker.adopt_broadcast_lists();
    let row = worker.archive.message(PEER, "m").unwrap().unwrap();
    assert_eq!(row.content, Content::Revoked);
}

#[test]
fn a_senders_chat_deleted_past_every_message_is_not_made_again() {
    let (mut worker, _e, _i, _w) = worker();
    worker.archive.ensure_chat(LIST, "x").unwrap();
    worker
        .archive
        .insert_message(&received_from(LIST, "m", 100, PEER), None)
        .unwrap();
    worker.archive.bump_unread(LIST).unwrap();
    worker.archive.remove_chat_through(PEER, 500, true).unwrap();
    worker.adopt_broadcast_lists();
    let chat = worker.archive.chat(PEER).unwrap();
    assert!(
        chat.is_none(),
        "the deleted chat came back: {:?}",
        chat.map(|c| (c.unread, c.last_activity))
    );
}

#[test]
fn a_list_with_a_sender_without_a_chat_moves_the_others_once() {
    let (mut worker, _e, _i, _w) = worker();
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker
        .archive
        .insert_message(&received_from(LIST, "a", 100, PEER), None)
        .unwrap();
    worker
        .archive
        .insert_message(&received_from(LIST, "odd", 150, "fixture@g.us"), None)
        .unwrap();
    worker.adopt_broadcast_lists();
    assert!(worker.archive.message(PEER, "a").unwrap().is_some());
    assert!(worker.archive.message(LIST, "odd").unwrap().is_some());
    assert_eq!(broadcast_chats(&worker), [LIST.to_owned()]);
    // The next start finds the same and changes nothing.
    worker.adopt_broadcast_lists();
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 1);
    assert!(worker.archive.message(LIST, "odd").unwrap().is_some());
}

/// An older build run in between files list messages again; the next
/// start of this one moves them.
#[test]
fn list_chats_an_older_build_files_later_move_at_the_next_start() {
    let (mut worker, _e, _i, _w) = worker();
    worker.adopt_broadcast_lists();
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker
        .archive
        .insert_message(&received_from(LIST, "later", 100, PEER), None)
        .unwrap();
    worker.adopt_broadcast_lists();
    assert!(worker.archive.message(PEER, "later").unwrap().is_some());
    assert!(broadcast_chats(&worker).is_empty());
}

/// What was removed from the list chat an older build kept stays
/// removed when the same message comes again, live or as a placeholder.
#[test]
fn what_the_list_chat_removed_does_not_come_back_in_the_senders_chat() {
    let (mut worker, _e, _i, _w) = worker();
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker.archive.remove_chat_through(LIST, 150, true).unwrap();
    worker
        .archive
        .confirm_message_removal(ME, &[LIST.to_owned()], "deleted")
        .unwrap();
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &list_info("cleared", 100),
    );
    worker.ingest_undecryptable(
        &list_info("deleted", 200),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &list_info("deleted", 200),
    );
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &list_info("new", 300),
    );
    let ids: Vec<String> = worker
        .archive
        .messages(PEER, None, 10)
        .unwrap()
        .into_iter()
        .map(|message| message.id)
        .collect();
    assert_eq!(ids, ["new"]);
}

/// An unreadable list message's placeholder names the contact as its
/// sender, as the message itself does.
#[test]
fn an_unreadable_list_message_is_from_the_contact() {
    let (mut worker, _e, _i, _w) = worker();
    worker.learn_lid("167650256810092", "4917663430455");
    let mut info = list_info("m", 100);
    info.source.sender = LIST.parse().unwrap();
    worker.ingest_undecryptable(
        &info,
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    let row = worker.archive.message(PEER, "m").unwrap().unwrap();
    assert_eq!(row.sender, PEER);
    assert_eq!(
        worker.archive.broadcast_list(PEER, "m").unwrap().as_deref(),
        Some(LIST)
    );
}

/// A recovered message (a placeholder resend) can come back from the
/// list without its sender: whatsapp-rust then reports the list as the
/// sender too.
fn senderless_list_info(id: &str, timestamp: i64) -> MessageInfo {
    MessageInfo {
        id: id.into(),
        source: MessageSource {
            chat: LIST.parse().unwrap(),
            sender: LIST.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(timestamp).unwrap(),
        ..Default::default()
    }
}

#[test]
fn a_recovered_list_message_without_its_sender_never_makes_a_list_chat() {
    let (mut worker, _e, _i, _w) = worker();
    worker.ingest_undecryptable(
        &list_info("m", 100),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &senderless_list_info("m", 100),
    );
    let row = worker.archive.message(PEER, "m").unwrap().unwrap();
    assert_eq!(row.content, Content::text("Hello fixture"));
    assert_eq!(row.sender, PEER);
    // Nothing waits for this one: it has nowhere to go.
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &senderless_list_info("n", 110),
    );
    worker.ingest_undecryptable(
        &senderless_list_info("o", 120),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    assert!(broadcast_chats(&worker).is_empty());
    assert!(worker.archive.message(PEER, "n").unwrap().is_none());
}

#[test]
fn our_phones_reaction_to_a_list_message_reaches_it() {
    let react = |worker: &mut Worker, sent_at: i64| {
        let mut proto = wa::Message::default();
        proto.reaction_message = MessageField::some({
            let mut proto = wa::message::ReactionMessage::default();
            proto.key = MessageField::some({
                let mut proto = wa::MessageKey::default();
                proto.remote_jid = Some(LIST.into());
                proto.from_me = Some(false);
                proto.id = Some("m".into());
                proto.participant = Some(PEER_LID.into());
                proto
            });
            proto.text = Some("\u{1f44d}".into());
            proto.sender_timestamp_ms = Some(sent_at);
            proto
        });
        let info = MessageInfo {
            id: format!("reaction-{sent_at}").into(),
            source: MessageSource {
                chat: LIST.parse().unwrap(),
                sender: ME.parse().unwrap(),
                is_from_me: true,
                is_group: true,
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(sent_at / 1000).unwrap(),
            ..Default::default()
        };
        worker.ingest(&Arc::new(proto), &info);
    };
    for react_first in [false, true] {
        let (mut worker, _e, _i, _w) = worker();
        if react_first {
            // Offline, the reaction can come before its message.
            react(&mut worker, 150_000);
        }
        worker.ingest(
            &Arc::new(wa::Message::text("Hello fixture")),
            &list_info("m", 100),
        );
        if !react_first {
            react(&mut worker, 150_000);
        }
        assert_eq!(
            reactions(&worker, "m"),
            [(ME.into(), "\u{1f44d}".into())],
            "react first: {react_first}"
        );
        assert!(broadcast_chats(&worker).is_empty());
    }
}
/// A placeholder from the contact's list waits in the chat with them.
/// Deleting the empty list chat that an earlier version left sets that
/// chat's removal point to now; the message itself, coming later with
/// its original time, still fills the placeholder in.
#[test]
fn a_waiting_placeholder_fills_in_after_the_list_chat_was_deleted() {
    let (mut worker, _e, _i, _w) = worker();
    worker.ingest_undecryptable(
        &list_info("m", 100),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker
        .archive
        .remove_chat_through(LIST, 1000, true)
        .unwrap();
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &list_info("m", 100),
    );
    assert_eq!(
        worker.archive.message(PEER, "m").unwrap().unwrap().content,
        Content::text("Hello fixture")
    );
}

#[test]
fn a_list_message_newer_than_the_list_chats_removal_is_filed() {
    let (mut worker, _e, _i, _w) = worker();
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker
        .archive
        .remove_chat_through(LIST, 150, false)
        .unwrap();
    worker.ingest(
        &Arc::new(wa::Message::text("Hello fixture")),
        &list_info("n", 151),
    );
    assert!(worker.archive.message(PEER, "n").unwrap().is_some());
}

/// A message stays in the list chat because the contact's chat was
/// cleared past it. The contact then deletes it for everyone through
/// the list: the deletion reaches the copy in the list chat.
#[test]
fn a_deletion_for_everyone_reaches_a_message_left_in_the_list_chat() {
    let (mut worker, _e, _i, _w) = worker();
    worker.learn_lid("167650256810092", "4917663430455");
    worker.archive.ensure_chat(LIST, "1234567890").unwrap();
    worker
        .archive
        .insert_message(&received_from(LIST, "old", 100, PEER), None)
        .unwrap();
    worker.archive.ensure_chat(PEER, "Peer").unwrap();
    worker
        .archive
        .remove_chat_through(PEER, 150, false)
        .unwrap();
    worker.adopt_broadcast_lists();
    assert!(worker.archive.message(LIST, "old").unwrap().is_some());
    worker.ingest(
        &Arc::new(list_protocol(
            wa::message::protocol_message::Type::REVOKE,
            "old",
        )),
        &list_info("revoke", 200),
    );
    assert_eq!(
        worker
            .archive
            .message(LIST, "old")
            .unwrap()
            .unwrap()
            .content,
        Content::Revoked
    );
    assert!(worker.archive.message(PEER, "old").unwrap().is_none());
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
