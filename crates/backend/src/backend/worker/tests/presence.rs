//! Presence requests and our own availability.

use super::*;

#[tokio::test]
async fn a_contacts_presence_is_asked_for_by_privacy_id_when_known() {
    let directory = tempfile::tempdir().unwrap();
    let client = offline_client(&directory).await;
    for (chat, asked) in [
        ("4915700000001@s.whatsapp.net", "100000000001@lid"),
        ("100000000001@lid", "100000000001@lid"),
        // No mapping: the number is all there is.
        (
            "4915700000002@s.whatsapp.net",
            "4915700000002@s.whatsapp.net",
        ),
    ] {
        let target = presence_target(&client, chat.parse().unwrap()).await;
        assert_eq!(target.to_string(), asked);
    }
}

#[tokio::test]
async fn a_presence_answer_by_privacy_id_reaches_the_phone_chat() {
    let directory = tempfile::tempdir().unwrap();
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.client = Some(offline_client(&directory).await);
    assert!(worker.lid_to_pn.is_empty());
    let presence = wa_events::PresenceUpdate::builder()
        .from("100000000001@lid".parse().unwrap())
        .status(PresenceStatus::Unavailable)
        .maybe_last_seen(whatsapp_rust::wacore::time::from_secs(1_700_000_000))
        .build();
    worker
        .handle_wa_event(Arc::new(wa_events::Event::Presence(presence)))
        .await;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Presence { id, online: false, last_seen: Some(1_700_000_000) }
            if id == "4915700000001@s.whatsapp.net"
    )));
}

#[tokio::test]
async fn a_presence_request_that_could_not_be_sent_waits_for_the_connection() {
    const CHAT: &str = "4915700000001@s.whatsapp.net";
    let directory = tempfile::tempdir().unwrap();
    let (mut worker, _events, _, mut wa_events) = receipt_tests::worker();
    worker.client = Some(offline_client(&directory).await);

    // The chat reopened at startup loads before the connection is up.
    worker.status = LinkStatus::Connecting;
    worker.load_chat(CHAT.into(), None);
    assert!(worker.presence.waiting.contains(CHAT));
    assert!(!worker.presence.subscribed.contains(CHAT));

    // Connected to the worker but not on the wire: the request fails.
    worker.status = LinkStatus::Connected;
    worker.load_chat(CHAT.into(), None);
    assert!(worker.presence.subscribed.contains(CHAT));
    worker.presence.waiting.clear();
    let event = tokio::time::timeout(Duration::from_secs(1), wa_events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        &event,
        RuntimeEvent::PresenceNotSubscribed { chat } if chat == CHAT
    ));
    worker.runtime_event(event).await;
    assert!(worker.presence.waiting.contains(CHAT));
    assert!(!worker.presence.subscribed.contains(CHAT));
}

#[tokio::test]
async fn failed_presence_send_retries_when_the_window_state_repeats() {
    let (mut worker, _events, _, mut wa_events) = receipt_tests::worker();
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        directory.path().join("session.db").to_str().unwrap(),
    )
    .await
    .unwrap();
    let bot = host_owned_presence(Bot::builder().with_backend(store))
        .build()
        .await
        .unwrap();
    let client = bot.client();
    client
        .persistence_manager()
        .process_command(whatsapp_rust::store::commands::DeviceCommand::SetPushName(
            "CosmicZap".to_owned(),
        ))
        .await;
    worker.client = Some(client);
    worker.presence.wanted = true;
    worker.presence.sent = Some(true);
    worker.push_name_synced();
    assert!(
        worker.presence.in_flight,
        "push-name sync reannounces even an already confirmed state"
    );

    let RuntimeEvent::PresenceSent {
        generation,
        online,
        succeeded,
    } = tokio::time::timeout(Duration::from_secs(1), wa_events.recv())
        .await
        .unwrap()
        .unwrap()
    else {
        panic!("presence attempt should report its result");
    };
    assert!(online);
    assert!(!succeeded, "an unconnected client cannot send presence");
    worker.presence_sent(generation, online, succeeded);
    assert_eq!(worker.presence.sent, None, "failed sends are not recorded");

    worker.set_online(true);
    assert!(
        worker.presence.in_flight,
        "repeating the wanted state retries an unsuccessful announcement"
    );

    worker.push_name_synced();
    assert!(worker.presence.refresh_pending);
    let RuntimeEvent::PresenceSent {
        generation,
        online,
        succeeded,
    } = tokio::time::timeout(Duration::from_secs(1), wa_events.recv())
        .await
        .unwrap()
        .unwrap()
    else {
        panic!("presence retry should report its result");
    };
    worker.presence_sent(generation, online, succeeded);
    assert!(
        worker.presence.in_flight,
        "push-name sync reannounces after an overlapping presence request"
    );
    assert!(!worker.presence.refresh_pending);
}

#[test]
fn leaving_the_window_waits_before_going_unavailable() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.set_online(true);
    worker.set_online(false);
    assert!(!worker.unavailable_due());
    worker.presence.changed = Instant::now() - PRESENCE_LINGER;
    worker.set_online(false);
    assert!(
        worker.unavailable_due(),
        "repeating the same state does not restart the wait"
    );
    worker.presence.sent = Some(false);
    assert!(!worker.unavailable_due(), "announced once per connection");
    worker.set_online(true);
    assert!(!worker.unavailable_due());
}
