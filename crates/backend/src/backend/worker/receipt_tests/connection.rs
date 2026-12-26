//! Pairing, starting and logging out.

use super::*;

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
        worker.pairing.qr.as_deref(),
        Some("https://wa.me/settings/linked_devices#ref,noise,identity,adv,0")
    );
}

/// A spent QR-only link ends in a client the library shut down for good,
/// so the worker must ask for a fresh one: reconnecting the old client
/// left the linking screen on "Waiting for a code from WhatsApp…" forever.
#[tokio::test]
async fn spent_pairing_refs_start_a_fresh_client() {
    let (mut worker, _events, mut commands, _wa) = worker();
    worker.pairing.qr = Some("https://wa.me/settings/linked_devices#ref".into());
    worker
        .handle_wa_event(Arc::new(wa_events::Event::PairingQrCodesExhausted(
            wa_events::PairingQrCodesExhausted::builder()
                .disconnected(true)
                .build(),
        )))
        .await;
    assert!(
        worker.pairing.qr.is_none(),
        "the spent code stops being shown"
    );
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
    worker.pairing.code = Some("FWAP1234".into());
    worker.pairing.phone = Some("15550001111".into());
    worker
        .handle_wa_event(Arc::new(wa_events::Event::PairingQrCodesExhausted(
            wa_events::PairingQrCodesExhausted::builder()
                .disconnected(false)
                .build(),
        )))
        .await;
    assert!(commands.try_recv().is_err(), "the pairing client stays");
    assert_eq!(worker.pairing.code.as_deref(), Some("FWAP1234"));
}

/// A failed phone-number request after the QR refs were spent leaves
/// nothing on screen; the worker asks for a client that can show a code.
#[tokio::test]
async fn a_failed_pair_code_request_brings_the_qr_back() {
    let (mut worker, _events, mut commands, _wa) = worker();
    worker.pairing.phone = Some("15550001111".into());
    worker
        .handle_wa_event(Arc::new(wa_events::Event::PairingCodeError(
            wa_events::PairingCodeError::builder()
                .error("Synthetic refusal".into())
                .build(),
        )))
        .await;
    assert_eq!(worker.pairing.phone.as_deref(), None);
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
