//! Linking, connecting and starting over.

use super::*;

#[test]
fn linked_device_is_a_consistent_browser_without_names() {
    let device = linked_device();
    assert_eq!(
        device.platform_type,
        Some(wa::device_props::PlatformType::CHROME)
    );
    // The browser row asks for no full backfill, and nothing here may
    // claim a version: the application's own is nobody's business.
    assert_eq!(device.require_full_sync, None);
    assert!(device.history_sync_config.is_none());
    assert!(device.version.is_none());
    let os = device.os.expect("an operating system family");
    assert_eq!(os, "Linux");
    let sent = os.to_lowercase();
    assert!(!sent.contains("zap") && !sent.contains("cosmic"));
    let host = crate::util::hostname().to_lowercase();
    assert!(host.is_empty() || host == sent || !sent.contains(&host));
}

#[test]
fn linked_device_agrees_with_the_connection_profile() {
    use whatsapp_rust::wacore::client_profile::{ClientProfile, WebSubPlatform};
    let profile = ClientProfile::default();
    assert_eq!(
        profile.user_agent_platform,
        wa::client_payload::user_agent::Platform::WEB
    );
    assert!(profile.include_web_info);
    assert_eq!(profile.web_sub_platform, WebSubPlatform::WEB_BROWSER);
}

#[test]
fn linked_device_is_the_same_on_every_start() {
    let (first, second) = (linked_device(), linked_device());
    assert_eq!(first.os, second.os);
    assert_eq!(first.platform_type, second.platform_type);
}

#[test]
fn only_chat_history_chunks_say_history_is_loading() {
    // INITIAL_BOOTSTRAP, FULL and RECENT are the history a new link waits for.
    for sync_type in [0, 2, 3] {
        assert!(loads_chat_history(sync_type), "{sync_type}");
    }
    // INITIAL_STATUS_V3, PUSH_NAME and NON_BLOCKING_DATA arrive after an
    // ordinary reconnect; ON_DEMAND and RECENT_CONVERSATIONS_ON_DEMAND
    // answer a request; a type added later says nothing about it either.
    for sync_type in [1, 4, 5, ON_DEMAND, 9, 7, -1] {
        assert!(!loads_chat_history(sync_type), "{sync_type}");
    }
}

#[tokio::test]
async fn a_lost_socket_without_a_disconnect_event_starts_reconnecting() {
    let (mut worker, events, _commands, _wa) = super::super::receipt_tests::worker();
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        directory.path().join("session.db").to_str().unwrap(),
    )
    .await
    .unwrap();
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    let client = bot.client();
    assert!(!client.is_socket_connected());
    worker.client = Some(client);
    worker.status = LinkStatus::Connected;

    worker.watch_link();
    assert!(matches!(worker.status, LinkStatus::Connecting));
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::Link(LinkStatus::Connecting)
    ));
    worker.watch_link();
    assert!(events.try_recv().is_err(), "only one recovery is requested");
}

#[test]
fn starting_over_keeps_the_old_archive_and_forgets_the_link() {
    let root = std::env::temp_dir().join(format!("cosmiczap-start-over-{}", std::process::id()));
    let dirs = crate::paths::AppDirs::under(&root);
    dirs.ensure().unwrap();
    std::fs::write(dirs.archive_db(), b"encrypted").unwrap();
    let mut wal = dirs.archive_db().into_os_string();
    wal.push("-wal");
    std::fs::write(&wal, b"log").unwrap();
    std::fs::write(dirs.session_db(), b"keys").unwrap();
    let kept = set_aside_unreadable_archive(&dirs.as_account()).unwrap();
    assert_eq!(std::fs::read(&kept).unwrap(), b"encrypted");
    let mut kept_wal = kept.clone().into_os_string();
    kept_wal.push("-wal");
    assert_eq!(std::fs::read(kept_wal).unwrap(), b"log");
    assert!(!dirs.archive_db().exists());
    assert!(!dirs.session_db().exists());
    let _ = std::fs::remove_dir_all(root);
}
