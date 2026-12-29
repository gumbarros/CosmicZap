//! Contacts, their names and our own profile.

use super::*;

/// A failed number check leaves contacts and conversation state unchanged.
#[tokio::test]
async fn failed_number_check_never_saves_a_contact_or_opens_a_chat() {
    let (mut worker, events, mut commands, _) = super::super::receipt_tests::worker();
    worker
        .handle_command(Command::ContactChecked {
            generation: 0,
            request: 42,
            phone: "15550000001".into(),
            full_name: Some("Fixture".into()),
            first_name: None,
            to_phone: true,
            registered: Err("Synthetic network failure".into()),
        })
        .await;
    assert!(commands.try_recv().is_err());
    let failures: Vec<_> = events.try_iter().collect();
    assert!(matches!(
        failures.as_slice(),
        [Event::ContactFailed { request: 42, .. }]
    ));
    assert!(
        worker
            .archive
            .contact("15550000001@s.whatsapp.net")
            .unwrap()
            .is_none()
    );
}

/// A Brazilian mobile typed with its ninth digit, registered on WhatsApp without it, opens
/// the chat under the registered number, where messages are delivered (#1030).
#[tokio::test]
async fn a_contact_opens_under_the_number_whatsapp_has_it_under() {
    let (mut worker, events, _, _) = super::super::receipt_tests::worker();
    worker
        .handle_command(Command::ContactChecked {
            generation: worker.contact_generation,
            request: 42,
            phone: "5571988887777".into(),
            full_name: None,
            first_name: None,
            to_phone: false,
            registered: Ok(Some("557188887777".into())),
        })
        .await;
    let events: Vec<_> = events.try_iter().collect();
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::ContactReady { request: 42, id, .. } if id == "557188887777@s.whatsapp.net"
        )),
        "{events:?}"
    );
}

#[test]
fn the_registered_number_comes_from_whatsapps_answer() {
    let pn = |user: &str| Jid::pn(user);
    // The answer names the account by its registered number, without the ninth digit.
    assert_eq!(
        registered_number("5571988887777", &pn("557188887777"), None),
        "557188887777"
    );
    // A privacy id answer carries the number beside it.
    let lid: Jid = "200000000000001@lid".parse().unwrap();
    assert_eq!(
        registered_number("5571988887777", &lid, Some(&pn("557188887777"))),
        "557188887777"
    );
    // An answer that names no phone number leaves the typed one.
    assert_eq!(
        registered_number("5571988887777", &lid, None),
        "5571988887777"
    );
    assert_eq!(
        registered_number("15550000001", &pn("15550000001"), None),
        "15550000001"
    );
}

/// Malformed recipients are rejected before any number lookup is dispatched.
#[tokio::test]
async fn malformed_numbers_are_refused_before_contact_lookup() {
    let (mut worker, events, _, _) = super::super::receipt_tests::worker();
    worker
        .handle_command(Command::NewContact {
            request: 42,
            phone: "+1 (555) 123-4567 ext. 89".into(),
            full_name: None,
            first_name: None,
            to_phone: false,
        })
        .await;
    assert!(events.try_iter().any(|event| matches!(event, Event::ContactFailed { request: 42, error } if error == "Enter a valid international phone number")));
}

/// A lookup completion from an earlier account session is discarded.
#[tokio::test]
async fn contact_completions_cannot_cross_account_sessions() {
    for full_name in [None, Some("Fixture".to_owned())] {
        let (mut worker, events, _, _) = super::super::receipt_tests::worker();
        let generation = worker.contact_generation;
        worker.on_logged_out().await;
        events.try_iter().for_each(drop);
        worker
            .handle_command(Command::ContactChecked {
                generation,
                request: 42,
                phone: "15550000001".into(),
                full_name,
                first_name: None,
                to_phone: true,
                registered: Ok(Some("15550000001".into())),
            })
            .await;
        worker
            .handle_command(Command::ContactSaved {
                generation,
                id: "15550000001@s.whatsapp.net".into(),
                name: "Fixture".into(),
                first_name: None,
                error: None,
            })
            .await;
        assert!(events.try_iter().next().is_none());
        assert!(
            worker
                .archive
                .contact("15550000001@s.whatsapp.net")
                .unwrap()
                .is_none()
        );
    }
}

/// A contact saved here, or removed on the phone, joins or leaves the
/// saved contacts a status audience is made of at once.
#[tokio::test]
async fn saving_and_removing_a_contact_follows_the_status_audience() {
    let (mut worker, _events, _, _) = super::super::receipt_tests::worker();
    let id = "15550000001@s.whatsapp.net";
    worker
        .handle_command(Command::ContactSaved {
            generation: worker.contact_generation,
            id: id.into(),
            name: "Fixture".into(),
            first_name: None,
            error: None,
        })
        .await;
    assert!(worker.contacts[id].saved, "the cache knows at once");
    worker.on_contact_removed(&id.parse().expect("a jid"));
    assert!(!worker.contacts[id].saved);
    assert!(!worker.archive.contact(id).unwrap().expect("kept").saved);
}

/// A reconnect preserves valid lookups belonging to the same account.
#[tokio::test]
async fn reconnecting_the_same_account_keeps_contact_checks_current() {
    let (mut worker, _, _, _) = super::super::receipt_tests::worker();
    let generation = worker.contact_generation;
    worker.stop_bot().await;
    assert_eq!(worker.contact_generation, generation);
}

#[test]
fn a_contact_card_escapes_the_characters_a_vcard_reserves() {
    let card = contact_vcard(r"Silva; João, Jr \ filho", "5511999990000");
    assert!(
        card.contains("\nFN:Silva\\; João\\, Jr \\\\ filho\n"),
        "{card}"
    );
}

#[test]
fn a_contact_card_carries_the_name_and_the_whatsapp_number() {
    let card = contact_vcard("Ana\nSilva", "5511999990000");
    let lines: Vec<&str> = card.lines().collect();
    assert_eq!(
        lines,
        [
            "BEGIN:VCARD",
            "VERSION:3.0",
            "N:;Ana Silva;;;",
            "FN:Ana Silva",
            "TEL;type=CELL;waid=5511999990000:+5511999990000",
            "END:VCARD",
        ]
    );
    let message = outgoing_contact("Ana", &card);
    let sent = message.contact_message.as_option().expect("contact");
    assert_eq!(sent.display_name.as_deref(), Some("Ana"));
    assert_eq!(sent.vcard.as_deref(), Some(card.as_str()));
}

#[test]
fn a_contact_update_keeps_its_whole_first_name() {
    const ID: &str = "15551234568@s.whatsapp.net";
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    let update = |full: &str, first: &str| {
        wa_events::ContactUpdate::builder()
            .jid(Jid::pn("15551234568"))
            .timestamp(whatsapp_rust::wacore::time::from_millis_or_now(1))
            .action(Box::new({
                let mut proto = wa::sync_action_value::ContactAction::default();
                proto.full_name = Some(full.into());
                proto.first_name = Some(first.into());
                proto
            }))
            .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(false))
            .build()
    };
    worker.on_contact_update(&update("My Dih", "My Dih"));
    let stored = worker.archive.contact(ID).expect("reads").expect("stored");
    assert_eq!(stored.first_name.as_deref(), Some("My Dih"));
    assert_eq!(worker.contacts[ID].first_name.as_deref(), Some("My Dih"));

    worker.on_contact_update(&update("My Dih", ""));
    assert_eq!(
        worker.contacts[ID].first_name, None,
        "an empty first name is none"
    );
    let stored = worker.archive.contact(ID).expect("reads").expect("stored");
    assert_eq!(stored.first_name, None);
}

#[test]
fn the_contact_replay_brings_first_names_saved_before_they_were_kept() {
    const ID: &str = "15551234568@s.whatsapp.net";
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    worker.first_names.recovered = false;
    // Synced before first names were kept: the full name alone.
    let contact = Contact {
        id: ID.into(),
        full_name: Some("Mary Ann Evans".into()),
        first_name: None,
        push_name: None,
        saved: false,
    };
    worker.archive.upsert_contact(&contact).expect("stores");
    worker.contacts.insert(ID.into(), contact);
    // The snapshot replays the contact with its first name.
    worker.on_contact_update(
        &wa_events::ContactUpdate::builder()
            .jid(Jid::pn("15551234568"))
            .timestamp(whatsapp_rust::wacore::time::from_millis_or_now(1))
            .action(Box::new({
                let mut proto = wa::sync_action_value::ContactAction::default();
                proto.full_name = Some("Mary Ann Evans".into());
                proto.first_name = Some("Mary Ann".into());
                proto
            }))
            .sync_origin(whatsapp_rust::types::events::AppStateSyncOrigin::from_full_sync(true))
            .build(),
    );
    let stored = worker.archive.contact(ID).expect("reads").expect("stored");
    assert_eq!(stored.first_name.as_deref(), Some("Mary Ann"));

    // An unfinished replay is asked again on the next connection.
    worker.first_names.recovering = true;
    worker.first_names_recovered(false);
    assert!(!worker.first_names.recovered && !worker.first_names.recovering);
    assert_eq!(
        worker
            .archive
            .meta(contact_names::FIRST_NAMES_RECOVERED)
            .unwrap(),
        None
    );
    // A finished one is never asked again.
    worker.first_names_recovered(true);
    assert!(worker.first_names.recovered);
    assert_eq!(
        worker
            .archive
            .meta(contact_names::FIRST_NAMES_RECOVERED)
            .unwrap()
            .as_deref(),
        Some("complete")
    );
}

#[test]
fn fallback_names_read_as_phones_or_ids() {
    assert_eq!(
        fallback_name("393331234567@s.whatsapp.net"),
        "+39 333 123 4567"
    );
    assert_eq!(fallback_name("1-2@g.us"), "");
    assert_eq!(fallback_name("42@lid"), "42");
}

#[test]
fn an_account_without_about_text_loads_none() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.archive.set_meta("me_about", "").unwrap();
    worker.load_state();
    assert_eq!(worker.own.about, None);
    worker.archive.set_meta("me_about", "Busy").unwrap();
    worker.load_state();
    assert_eq!(worker.own.about.as_deref(), Some("Busy"));
}

#[tokio::test]
async fn a_saved_profile_updates_our_name_and_about() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker
        .handle_command(Command::ProfileSaved {
            session: worker.account_session,
            name: Some("Carmine".into()),
            about: Some("Busy".into()),
            picture: false,
        })
        .await;
    assert_eq!(worker.own.name.as_deref(), Some("Carmine"));
    assert_eq!(worker.own.about.as_deref(), Some("Busy"));
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Me { name: Some(name), about: Some(about), .. }
            if name == "Carmine" && about == "Busy"
    )));
    // Clearing the About keeps the name.
    worker
        .handle_command(Command::ProfileSaved {
            session: worker.account_session,
            name: None,
            about: Some(String::new()),
            picture: false,
        })
        .await;
    assert_eq!(worker.own.name.as_deref(), Some("Carmine"));
    assert_eq!(worker.own.about, None);
    assert_eq!(
        worker.archive.meta("me_about").unwrap().as_deref(),
        Some("")
    );
}

#[tokio::test]
async fn a_saved_profile_from_an_old_session_is_ignored() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let session = worker.account_session;
    worker.account_session += 1;
    worker.archive.set_meta("me_name", "New name").unwrap();
    worker.archive.set_meta("me_about", "New about").unwrap();
    worker.own.name = Some("New name".into());
    worker.own.about = Some("New about".into());
    let avatar = worker.avatar_file(&worker.me(), false);
    std::fs::create_dir_all(avatar.parent().unwrap()).unwrap();
    std::fs::write(&avatar, b"new account's picture").unwrap();

    worker
        .handle_command(Command::ProfileSaved {
            session,
            name: Some("Old name".into()),
            about: Some("Old about".into()),
            picture: true,
        })
        .await;

    assert_eq!(
        worker.archive.meta("me_name").unwrap().as_deref(),
        Some("New name")
    );
    assert_eq!(
        worker.archive.meta("me_about").unwrap().as_deref(),
        Some("New about")
    );
    assert_eq!(worker.own.name.as_deref(), Some("New name"));
    assert_eq!(worker.own.about.as_deref(), Some("New about"));
    assert!(avatar.is_file(), "the new account keeps its picture");
    assert!(events.try_recv().is_err());
}

/// A business on WhatsApp's Cloud API answers from a hosted device
/// (`:99@hosted` or `:99@hosted.lid`), which belongs to the ordinary
/// account: its messages go in the chat with that number, never a chat
/// of their own called "Unknown".
#[test]
fn hosted_devices_file_under_their_account() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let pn = "12025550123@s.whatsapp.net";
    let hosted: Jid = "12025550123:99@hosted".parse().unwrap();
    assert_eq!(worker.canonical(&hosted), pn);

    let hosted_lid: Jid = "100000000001:99@hosted.lid".parse().unwrap();
    assert_eq!(worker.canonical(&hosted_lid), "100000000001@lid");
    worker.learn_pair(&hosted_lid, &hosted);
    assert_eq!(worker.canonical(&hosted_lid), pn);
    assert_eq!(worker.canonical_str("100000000001@hosted.lid"), pn);
}

#[tokio::test]
async fn an_about_text_from_an_old_session_is_ignored() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let old = worker.account_session;
    worker.account_session = old.wrapping_add(1);
    worker.own.about = Some("New about".into());
    worker.archive.set_meta("me_about", "New about").unwrap();

    worker
        .handle_command(Command::MeInfo {
            session: old,
            about: Some("Old about".into()),
        })
        .await;

    assert_eq!(worker.own.about.as_deref(), Some("New about"));
    assert_eq!(
        worker.archive.meta("me_about").unwrap().as_deref(),
        Some("New about")
    );
    assert_eq!(events.try_iter().count(), 0);

    let session = worker.account_session;
    worker
        .handle_command(Command::MeInfo {
            session,
            about: None,
        })
        .await;
    assert_eq!(worker.own.about, None);
}

#[tokio::test]
async fn a_failed_profile_change_shows_only_in_its_own_session() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let old = worker.account_session;
    worker.account_session = old.wrapping_add(1);

    for (session, shown) in [(old, 0), (worker.account_session, 1)] {
        worker
            .handle_command(Command::ProfileFailed {
                session,
                error: "Could not change your name".into(),
            })
            .await;
        let errors = events
            .try_iter()
            .filter(|event| matches!(event, Event::Error(_)))
            .count();
        assert_eq!(errors, shown);
    }
}
