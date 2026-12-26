//! Editing a group and its photo.

use super::*;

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
    let generation = |worker: &Worker| worker.group_info.description_generation.get(chat).copied();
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
        worker.group_info.queue.front().map(String::as_str),
        Some(chat)
    );

    // A refused timer names the timer, not the group's name and photo,
    // and relearns the rights the same way.
    worker.group_info.queue.clear();
    worker.group_info.requested.clear();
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
        worker.group_info.queue.front().map(String::as_str),
        Some(chat)
    );

    worker.group_info.queue.clear();
    worker.group_info.requested.clear();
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
        worker.group_info.queue.is_empty(),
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
    assert_eq!(worker.group_info.queue.len(), 2, "asked once each");
    // Forced requests go to the front.
    worker.request_group_info("1-1@g.us", true);
    assert_eq!(
        worker.group_info.queue.front().map(String::as_str),
        Some("1-1@g.us")
    );
    // Without a client, processing schedules a retry.
    worker.pump_group_info();
    assert!(worker.group_info.queue.is_empty() || worker.group_info.retry.len() >= 2);
    // Permanent failures are not requeued.
    worker.group_info.retry.clear();
    worker.handle_failed_group("gone@g.us".to_owned(), true);
    assert!(worker.group_info.retry.is_empty());
    // Retry transient failures after their delay.
    worker.handle_failed_group("busy@g.us".to_owned(), false);
    assert_eq!(worker.group_info.retry.len(), 1);
    assert_eq!(worker.group_info.tries.get("busy@g.us"), Some(&1));
}
