//! GIF thumbnails and animations.

use super::*;

/// Tiles keep a small animated WebP, falling back to the MP4 rendition.
#[test]
fn gif_thumbnails_prefer_webp_then_mp4() {
    let webp = serde_json::json!({
        "fixed_width_small": {"webp": "small.webp", "mp4": "small.mp4"}
    });
    assert_eq!(gif_rendition(&webp), Some(("small.webp".into(), "webp")));
    let wide = serde_json::json!({"fixed_width": {"webp": "wide.webp"}});
    assert_eq!(gif_rendition(&wide), Some(("wide.webp".into(), "webp")));
    let mp4 = serde_json::json!({
        "fixed_width_small": {"webp": null, "mp4": "small.mp4"}
    });
    assert_eq!(gif_rendition(&mp4), Some(("small.mp4".into(), "mp4")));
}

/// A GIF thumbnail reaches its cache path only once it is fully written.
#[test]
fn gif_cache_writes_are_published_after_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("thumb.webp");
    assert_eq!(store_gif(&path, b"complete"), Some(path.clone()));
    assert_eq!(std::fs::read(&path).unwrap(), b"complete");
    assert!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().ends_with(".part"))
    );
}

/// A failed GIF thumbnail publish leaves no staging file behind.
#[test]
fn failed_gif_cache_publish_leaves_no_partial_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("thumb.webp");
    std::fs::create_dir(&path).unwrap();
    assert_eq!(store_gif(&path, b"partial"), None);
    assert!(path.is_dir());
    assert!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().ends_with(".part"))
    );
}

/// A cached GIF animation is returned without a network fetch.
#[tokio::test]
async fn cached_gif_animation_is_returned_without_fetching() {
    let (mut worker, events, mut commands, _) = super::super::receipt_tests::worker();
    let dir = worker.dirs.cache.join("gifs");
    std::fs::create_dir_all(&dir).unwrap();
    let expected = dir.join("fixture.webp");
    std::fs::write(&expected, b"animation").unwrap();
    worker
        .handle_command(Command::FetchGifAnimation {
            id: "fixture".into(),
            url: "https://example.invalid/missing.webp".into(),
            extension: "webp".into(),
        })
        .await;
    let command = tokio::time::timeout(std::time::Duration::from_secs(2), commands.recv())
        .await
        .expect("animation command")
        .expect("animation command");
    worker.handle_command(command).await;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::GifAnimated { id, path: Some(path) }
            if id == "fixture" && path == expected
    )));
}
