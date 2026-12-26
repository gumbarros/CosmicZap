use super::*;
use std::io::Cursor;

mod albums;
mod channels;
mod commands;
mod connection;
mod contacts;
mod download_folders;
mod failures;
mod forwarding;
mod gifs;
mod link_preview;
mod live_location;
mod media_paths;
mod mentions;
mod outgoing;
mod parse;
mod presence;
mod privacy_recovery;
mod send_media;
mod transfers;

/// Without a proxy, the protocol library's own requests (its version
/// request, which linking needs, and media) trust `COSMICZAP_CA_BUNDLE`.
/// The bundle is read once from the environment, so a process of its own
/// runs the check: this same test, told the server's address.
#[tokio::test]
async fn the_client_built_without_a_proxy_trusts_the_certificate_bundle() {
    use whatsapp_rust::wacore::net::HttpRequest;
    const SERVER: &str = "COSMICZAP_TEST_HTTPS_SERVER";
    let directory = tempfile::tempdir().unwrap();
    if let Ok(url) = std::env::var(SERVER) {
        let (worker, _events, _, _) = receipt_tests::worker();
        let store = device_store::open(worker.locale, &directory.path().join("session.db"))
            .await
            .unwrap();
        // Build only: never run or spawn this bot, so it stays offline.
        let bot = worker.build_bot(store).await.unwrap();
        let answer = bot
            .client()
            .http_client()
            .execute(HttpRequest::get(&url))
            .await
            .unwrap();
        assert_eq!(answer.status_code, 200);
        return;
    }
    let bundle = directory.path().join("bundle.crt");
    std::fs::write(&bundle, cosmiczap_net::test_server::SERVER_AUTHORITY).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    for proxy in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        child
            .env_remove(proxy)
            .env_remove(proxy.to_ascii_lowercase());
    }
    let run = child
            .args([
                "--exact",
                "backend::worker::tests::the_client_built_without_a_proxy_trusts_the_certificate_bundle",
            ])
            .env("COSMICZAP_CA_BUNDLE", &bundle)
            .env(SERVER, cosmiczap_net::test_server::https_server())
            .output()
            .unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
}

pub(super) async fn offline_client(directory: &tempfile::TempDir) -> Arc<Client> {
    let store = whatsapp_rust::store::SqliteStore::open(
        directory.path().join("session.db").to_str().unwrap(),
    )
    .await
    .unwrap();
    // Build only: never run or spawn this bot, so the fixture stays offline.
    let bot = host_owned_presence(Bot::builder().with_backend(store))
        .build()
        .await
        .unwrap();
    let client = bot.client();
    client
        .add_lid_pn_mapping(
            "100000000001",
            "4915700000001",
            whatsapp_rust::wacore::types::lid_pn::LearningSource::Usync,
        )
        .await
        .unwrap();
    client
}
