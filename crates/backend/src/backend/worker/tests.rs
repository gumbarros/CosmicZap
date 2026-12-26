
#[test]
fn an_admin_revoke_names_a_member_by_privacy_id_in_a_lid_group() {
    use super::{AddressingMode, Jid, keyed_participant};
    let number: Jid = "5511900000000@s.whatsapp.net".parse().unwrap();
    let lid: Jid = "123456789@lid".parse().unwrap();
    assert_eq!(
        keyed_participant(number.clone(), AddressingMode::Lid, Some("123456789")),
        Some(lid.clone())
    );
    assert_eq!(
        keyed_participant(number.clone(), AddressingMode::Pn, Some("123456789")),
        Some(number.clone()),
        "a group addressed by numbers keyed it by number"
    );
    assert_eq!(
        keyed_participant(number, AddressingMode::Lid, None),
        None,
        "a revoke naming the number would delete nothing"
    );
    assert_eq!(
        keyed_participant(lid.clone(), AddressingMode::Lid, Some("987")),
        Some(lid)
    );
}

use super::*;

/// Whether a source holds only tests: a `tests` or `*_tests` module,
/// or a file inside its folder.
fn is_test_source(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem == "tests" || stem.ends_with("_tests"))
}

/// The worker's sources without its test files, for the tests that read
/// them. Line ends are `\n`, whatever the checkout holds.
fn shipped_worker_source() -> String {
    let backend = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/backend");
    let mut source = std::fs::read_to_string(backend.join("worker.rs")).expect("a source");
    let mut folders = vec![backend.join("worker")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("the worker's sources") {
            let path = entry.expect("an entry").path();
            if is_test_source(&path) {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                source.push_str(&std::fs::read_to_string(&path).expect("a source"));
            }
        }
    }
    source.replace("\r\n", "\n")
}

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
use std::io::Cursor;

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
    let (mut worker, events, _commands, _wa) = super::receipt_tests::worker();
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

/// A shutdown queued behind a search keeps the commands before it, which
/// is how an unsent draft survives quitting while the search was scanning.
#[test]
fn a_shutdown_behind_a_search_keeps_the_commands_queued_before_it() {
    let behind = behind_a_search(vec![
        Command::SearchMessages { query: "a".into() },
        Command::SearchMessages { query: "ab".into() },
        Command::SaveDraft {
            chat: "1@s.whatsapp.net".into(),
            text: "unsent".into(),
        },
        Command::Shutdown,
    ]);
    assert!(behind.shutdown, "the shutdown is reported after the rest");
    assert!(behind.pending.is_none(), "a shutdown drops the scan");
    assert!(
        matches!(
            behind.run.as_slice(),
            [Command::SaveDraft { text, .. }] if text == "unsent"
        ),
        "the draft queued before the shutdown still runs: {:?}",
        behind.run
    );
}

/// Devices picked while the archive opened reach the worker before the link starts, and the
/// newest pick wins, while the other commands stay queued.
#[tokio::test]
async fn devices_picked_before_the_link_starts_apply_first() {
    let (sender, mut inbox) = mpsc::unbounded_channel();
    let older = crate::settings::DevicePreferences {
        microphone: Some("old-mic".into()),
        ..Default::default()
    };
    let newer = crate::settings::DevicePreferences {
        microphone: Some("new-mic".into()),
        ..Default::default()
    };
    sender.send(Command::SetPreferredDevices(older)).unwrap();
    sender.send(Command::Reconnect).unwrap();
    sender
        .send(Command::SetPreferredDevices(newer.clone()))
        .unwrap();
    let mut early: VecDeque<Command> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
    assert_eq!(newest_device_preferences(&early), Some(newer));
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::SetPreferredDevices(_))
    ));
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::Reconnect)
    ));
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::SetPreferredDevices(_))
    ));
    sender.send(Command::Shutdown).unwrap();
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::Shutdown)
    ));
}

#[test]
fn settings_sent_while_the_archive_is_locked_are_kept() {
    let mut kept = VecDeque::new();
    for command in [
        Command::SetDownloadFolder(Some("old".into())),
        Command::SetKeepChatsArchived(false),
        Command::SearchMessages { query: "a".into() },
        Command::SetDownloadFolder(Some("new".into())),
    ] {
        keep_locked_setting(&mut kept, command);
    }
    assert_eq!(kept.len(), 2, "only the newest of each setting is kept");
    assert!(matches!(kept[0], Command::SetKeepChatsArchived(false)));
    assert!(matches!(
        &kept[1],
        Command::SetDownloadFolder(Some(folder)) if folder == std::path::Path::new("new")
    ));
}

/// Removing the account ends the worker and the window joins it, so a
/// scan queued behind the removal is dropped rather than freezing it.
#[test]
fn a_search_behind_an_account_removal_is_dropped() {
    let behind = behind_a_search(vec![
        Command::SearchMessages { query: "a".into() },
        Command::RemoveAccount,
    ]);
    assert!(behind.removed, "the removal is reported");
    assert!(behind.pending.is_none(), "the removal drops the scan");
    assert!(
        matches!(behind.run.as_slice(), [Command::RemoveAccount]),
        "the removal itself still runs: {:?}",
        behind.run
    );
}

/// Nothing in the queue ends the worker: the newest search runs.
#[test]
fn a_queue_that_does_not_end_the_worker_keeps_the_newest_search() {
    let behind = behind_a_search(vec![
        Command::SearchMessages { query: "a".into() },
        Command::SearchMessages { query: "ab".into() },
    ]);
    assert_eq!(behind.pending.as_deref(), Some("ab"));
    assert!(behind.run.is_empty(), "{:?}", behind.run);
}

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
    let (mut worker, events, mut commands, _) = super::receipt_tests::worker();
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

/// A failed number check leaves contacts and conversation state unchanged.
#[tokio::test]
async fn failed_number_check_never_saves_a_contact_or_opens_a_chat() {
    let (mut worker, events, mut commands, _) = super::receipt_tests::worker();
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
    let (mut worker, events, _, _) = super::receipt_tests::worker();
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
    let (mut worker, events, _, _) = super::receipt_tests::worker();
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
        let (mut worker, events, _, _) = super::receipt_tests::worker();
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
    let (mut worker, _events, _, _) = super::receipt_tests::worker();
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
    let (mut worker, _, _, _) = super::receipt_tests::worker();
    let generation = worker.contact_generation;
    worker.stop_bot().await;
    assert_eq!(worker.contact_generation, generation);
}

/// An album member's bare protobuf: only the association naming its parent.
fn album_member(parent: &str) -> wa::Message {
    let mut message = wa::Message::default();
    message.message_context_info = MessageField::some({
        let mut context = wa::MessageContextInfo::default();
        context.message_association = MessageField::some({
            let mut association = wa::MessageAssociation::default();
            association.association_type =
                Some(wa::message_association::AssociationType::MEDIA_ALBUM);
            association.parent_message_key = MessageField::some({
                let mut key = wa::MessageKey::default();
                key.id = Some(parent.into());
                key
            });
            association
        });
        context
    });
    message
}

/// Checks that album export never overwrites existing files or colliding attachment names.
#[test]
fn saving_an_album_preserves_existing_files_and_repeated_names() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.png");
    let folder = root.path().join("saved");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&source, b"synthetic picture").unwrap();
    std::fs::write(folder.join("photo.png"), b"keep this file").unwrap();
    let first = save_album_copy(&source, &folder, "photo.png").unwrap();
    let second = save_album_copy(&source, &folder, "photo.png").unwrap();
    assert_eq!(first.file_name().unwrap(), "photo (2).png");
    assert_eq!(second.file_name().unwrap(), "photo (3).png");
    assert_eq!(
        std::fs::read(folder.join("photo.png")).unwrap(),
        b"keep this file"
    );
    assert_eq!(std::fs::read(first).unwrap(), b"synthetic picture");
    assert_eq!(std::fs::read(second).unwrap(), b"synthetic picture");
}

/// Saving an attachment into its own folder under its own name keeps its bytes.
#[test]
fn saving_an_attachment_onto_itself_keeps_the_file() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("report.pdf");
    std::fs::write(&source, b"synthetic").unwrap();
    copy_unless_same_file(&source, &source).unwrap();
    assert_eq!(std::fs::read(&source).unwrap(), b"synthetic");
    let spelled = root.path().join(".").join("report.pdf");
    copy_unless_same_file(&source, &spelled).unwrap();
    assert_eq!(std::fs::read(&source).unwrap(), b"synthetic");
    let link = root.path().join("link.pdf");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    copy_unless_same_file(&source, &link).unwrap();
    assert_eq!(std::fs::read(&source).unwrap(), b"synthetic");
    let hard = root.path().join("hard.pdf");
    std::fs::hard_link(&source, &hard).unwrap();
    copy_unless_same_file(&source, &hard).unwrap();
    assert_eq!(std::fs::read(&hard).unwrap(), b"synthetic");
    let other = root.path().join("other.pdf");
    copy_unless_same_file(&source, &other).unwrap();
    assert_eq!(std::fs::read(&other).unwrap(), b"synthetic");
}

/// A save dialog reopens where the last one settled, not in Downloads (#1435).
#[test]
fn a_save_dialog_reopens_where_the_last_one_settled() {
    let save_dir = Arc::new(std::sync::Mutex::new(None));
    assert_eq!(remembered_save_dir(&save_dir), None);
    let expected_fallback =
        directories::UserDirs::new().and_then(|dirs| dirs.download_dir().map(Path::to_path_buf));
    assert_eq!(save_dialog_dir(None), expected_fallback);
    let root = tempfile::tempdir().unwrap();
    let chosen = root.path().join("PDFs");
    std::fs::create_dir(&chosen).unwrap();
    note_save_dir(&save_dir, &chosen);
    assert_eq!(remembered_save_dir(&save_dir), Some(chosen.clone()));
    assert_eq!(
        save_dialog_dir(remembered_save_dir(&save_dir)),
        Some(chosen.clone())
    );
    // The folder a Flatpak is handed for one file is not the one chosen.
    for portal in ["/run/user/1000/doc/a1b2c3d4", "/run/flatpak/doc/a1b2c3d4"] {
        note_save_dir(&save_dir, Path::new(portal));
        assert_eq!(remembered_save_dir(&save_dir), Some(chosen.clone()));
    }
    assert!(!in_document_portal(Path::new("/run/user/1000/other/doc")));
    // A folder that is gone gives way to Downloads.
    std::fs::remove_dir(&chosen).unwrap();
    assert_eq!(
        save_dialog_dir(remembered_save_dir(&save_dir)),
        expected_fallback
    );
}

/// Every account's worker shares the one remembered save folder (#1435).
#[test]
fn the_save_folder_is_shared_across_accounts() {
    assert!(Arc::ptr_eq(&shared_save_dir(), &shared_save_dir()));
}

/// A failed derived-row write keeps the album backfill retryable and preserves local paths.
#[test]
fn failed_album_backfill_retries_without_losing_downloaded_media() {
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let chat = "album-fixture@g.us";
    worker.archive.ensure_chat(chat, "Fixture").unwrap();
    let mut row = crate::archive::tests::message(chat, "photo", 100, false);
    let path = PathBuf::from("synthetic-photo.png");
    let mut attachment = media(None, None, None, None);
    attachment.path = Some(path.clone());
    row.content = Content::Image {
        motion: None,
        caption: Some("Synthetic caption".into()),
        media: attachment,
    };
    let raw = album_member("album-parent");
    worker
        .archive
        .insert_message(&row, Some(&raw.encode_to_vec()))
        .unwrap();
    crate::archive::tests::set_derived_update_failure(&worker.archive, true);
    worker.backfill_media_albums();
    assert!(worker.archive.meta("media_albums").unwrap().is_none());
    crate::archive::tests::set_derived_update_failure(&worker.archive, false);
    worker.backfill_media_albums();
    assert_eq!(
        worker.archive.meta("media_albums").unwrap().as_deref(),
        Some("1")
    );
    let stored = worker.archive.message(chat, "photo").unwrap().unwrap();
    assert_eq!(
        stored.content.media().unwrap().album.as_deref(),
        Some("album-parent")
    );
    assert_eq!(stored.content.media().unwrap().path.as_ref(), Some(&path));
}

/// Checks that derived media retains the protocol album parent used for grouping.
#[test]
fn album_parent_is_kept_on_derived_media() {
    let parent = "album-parent";
    let base = album_member(parent);
    assert_eq!(
        album_media(&base, media(None, None, None, None))
            .album
            .as_deref(),
        Some(parent)
    );
    assert_eq!(
        album_media(&wa::Message::default(), media(None, None, None, None)).album,
        None
    );
}

/// A motion photo sent inside an album is one album member with its clip,
/// and the clip, which reads the same association field, never becomes a
/// member or a message of its own.
#[test]
fn a_motion_photo_in_an_album_is_one_member_and_its_clip_is_not() {
    use wa::message_association::AssociationType;
    let mut photo = album_member("album-parent");
    photo.image_message = MessageField::some({
        let mut image = wa::message::ImageMessage::default();
        image.mimetype = Some("image/jpeg".into());
        image.context_info = MessageField::some({
            let mut context = wa::ContextInfo::default();
            context.paired_media_type =
                Some(wa::context_info::PairedMediaType::MOTION_PHOTO_PARENT);
            context
        });
        image
    });
    let Some(Content::Image { media, motion, .. }) = classify(&photo) else {
        panic!("the photo is a picture");
    };
    assert_eq!(media.album.as_deref(), Some("album-parent"));
    assert!(motion.is_some(), "the photo keeps its motion clip");

    // The clip names the photo, not the album, as its parent.
    let mut clip = album_member("photo");
    clip.message_context_info
        .as_option_mut()
        .and_then(|context| context.message_association.as_option_mut())
        .unwrap()
        .association_type = Some(AssociationType::MOTION_PHOTO);
    clip.associated_child_message = MessageField::some({
        let mut wrapper = wa::message::FutureProofMessage::default();
        wrapper.message = MessageField::some({
            let mut child = wa::Message::default();
            child.video_message = MessageField::some({
                let mut video = wa::message::VideoMessage::default();
                video.mimetype = Some("video/mp4".into());
                video
            });
            child
        });
        wrapper
    });
    assert_eq!(classify(&clip), None, "the clip is not a message");
    assert_eq!(
        motion_clip(&clip).map(|(parent, _)| parent).as_deref(),
        Some("photo")
    );
    // Even with the album's association on its wrapper, the paired clip
    // stays the photo's clip.
    let mut wrapped = clip.clone();
    wrapped
        .message_context_info
        .as_option_mut()
        .and_then(|context| context.message_association.as_option_mut())
        .unwrap()
        .association_type = Some(AssociationType::MEDIA_ALBUM);
    wrapped
        .associated_child_message
        .as_option_mut()
        .and_then(|wrapper| wrapper.message.as_option_mut())
        .and_then(|child| child.video_message.as_option_mut())
        .unwrap()
        .context_info = MessageField::some({
        let mut context = wa::ContextInfo::default();
        context.paired_media_type = Some(wa::context_info::PairedMediaType::MOTION_PHOTO_CHILD);
        context
    });
    assert_eq!(classify(&wrapped), None);
}

#[test]
fn only_phone_playable_audio_is_sent_as_an_audio_message() {
    let sent_as = |name: &str| {
        let mime = mime_guess2::from_path(name)
            .first_or_octet_stream()
            .to_string();
        whatsapp_audio_mime(&mime)
    };
    assert_eq!(sent_as("song.mp3"), Some("audio/mpeg"));
    assert_eq!(sent_as("memo.m4a"), Some("audio/mp4"));
    assert_eq!(sent_as("clip.aac"), Some("audio/aac"));
    assert_eq!(sent_as("note.ogg"), Some("audio/ogg"));
    assert_eq!(sent_as("note.opus"), Some("audio/ogg"));
    // These would arrive as an unplayable audio message converted on the
    // phone, not as the file that was attached (#162).
    for document in ["take.wav", "album.flac", "loop.aiff", "old.wma", "x.weba"] {
        assert_eq!(sent_as(document), None, "{document}");
    }
}

#[test]
fn a_receipt_the_account_hides_reaches_only_our_own_devices() {
    let person: Jid = "15550002222@s.whatsapp.net".parse().unwrap();
    let list: Jid = "1700000000@broadcast".parse().unwrap();
    for to in [&person, &list, &Jid::status_broadcast()] {
        // Receipts on in the account: the sender is told, if wanted.
        assert!(receipt_goes(to, true, true, false), "{to}");
        assert!(!receipt_goes(to, false, true, false), "{to}");
        assert!(!receipt_goes(to, false, true, true), "{to}");
        // Off, but the library does not know yet: it would tell the sender.
        assert!(!receipt_goes(to, true, false, false), "{to}");
        assert!(!receipt_goes(to, false, false, false), "{to}");
    }
    for wanted in [true, false] {
        // Off, and whatsapp-rust knows: a person's message gets the
        // private form, for our own devices (#501, #834).
        assert!(receipt_goes(&person, wanted, false, true));
        // A list or a status has no private form.
        assert!(!receipt_goes(&list, wanted, false, true));
        assert!(!receipt_goes(&Jid::status_broadcast(), wanted, false, true));
    }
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
fn only_mp4_video_is_sent_as_a_video_message() {
    let video = |name: &str| {
        let mime = mime_guess2::from_path(name)
            .first_or_octet_stream()
            .to_string();
        whatsapp_video_mime(&mime)
    };
    assert!(video("clip.mp4"));
    // WhatsApp drops these as video messages, so the recipient got
    // nothing (#553); they go as documents instead.
    for document in ["clip.mov", "clip.webm", "clip.mkv", "clip.avi", "clip.wmv"] {
        assert!(!video(document), "{document}");
    }
}

#[tokio::test]
async fn stalled_attachments_finish_with_a_retryable_error() {
    let result = with_attachment_deadline(
        Duration::from_millis(1),
        std::future::pending::<Result<(), String>>(),
    )
    .await;
    assert_eq!(result.unwrap_err(), "Download timed out");
    assert_eq!(
        with_attachment_deadline(Duration::from_secs(1), async { Ok(42) }).await,
        Ok(42)
    );
}

#[test]
fn a_staging_file_is_removed_when_its_download_ends_unpublished() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let (staging, mut file) = temporary_attachment_file(&path).unwrap();
    // A download dropped between writing and publishing leaves nothing,
    // however it ends; the guard removes the file even then.
    file.write_all(b"half").unwrap();
    drop(file);
    assert!(staging.is_file());
    drop(Staged(staging.clone()));
    assert!(!staging.exists());
}

#[tokio::test]
async fn a_deadline_that_cancels_a_download_removes_its_staging_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let (staging, file) = temporary_attachment_file(&path).unwrap();
    drop(file);
    let held = staging.clone();
    let result: Result<(), String> =
        with_attachment_deadline(Duration::from_millis(1), async move {
            // As in `fetch_attachment`: the guard outlives the writer, and
            // the deadline cancels the future while it is in flight.
            let _staged = Staged(held);
            std::future::pending::<()>().await;
            unreachable!()
        })
        .await;
    assert_eq!(result.unwrap_err(), "Download timed out");
    assert!(!staging.exists());
}

#[tokio::test]
async fn a_published_file_survives_its_staging_removal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let (staging, file) = temporary_attachment_file(&path).unwrap();
    drop(file);
    publish_attachment(&staging, &path).await.unwrap();
    drop(Staged(staging));
    assert!(path.is_file());
}

/// Builds a synthetic message carrying protocol quote context for parser regression tests.
fn message_quoting(sender: &str, sender_name: Option<&str>) -> Message {
    Message {
        id: "message".into(),
        chat: "15550001111@s.whatsapp.net".into(),
        sender: "15550001111@s.whatsapp.net".into(),
        sender_name: None,
        from_me: true,
        timestamp: 1,
        content: Content::text("reply"),
        status: Delivery::Sent,
        delivered_at: None,
        read_at: None,
        quoted: Some(Quoted {
            labelled: None,
            chat: None,
            id: "quoted".into(),
            sender: sender.into(),
            sender_name: sender_name.map(str::to_owned),
            summary: "quoted message".into(),
            mentions: Vec::new(),
        }),
        reactions: Vec::new(),
        history_order: None,
        edited: false,
        mentions: Vec::new(),
        forwarded: false,
        thumbnail: None,
    }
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
            .from_full_sync(false)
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
    worker.first_names_recovered = false;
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
            .from_full_sync(true)
            .build(),
    );
    let stored = worker.archive.contact(ID).expect("reads").expect("stored");
    assert_eq!(stored.first_name.as_deref(), Some("Mary Ann"));

    // An unfinished replay is asked again on the next connection.
    worker.first_names_recovering = true;
    worker.first_names_recovered(false);
    assert!(!worker.first_names_recovered && !worker.first_names_recovering);
    assert_eq!(
        worker
            .archive
            .meta(contact_names::FIRST_NAMES_RECOVERED)
            .unwrap(),
        None
    );
    // A finished one is never asked again.
    worker.first_names_recovered(true);
    assert!(worker.first_names_recovered);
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
fn polish_refreshes_a_stale_quote_label_when_the_sender_id_is_unchanged() {
    const SENDER: &str = "15551234567@s.whatsapp.net";
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    worker.contacts.insert(
        SENDER.into(),
        Contact {
            id: SENDER.into(),
            full_name: Some("Current Contact".into()),
            first_name: None,
            push_name: None,
            saved: false,
        },
    );
    let mut message = message_quoting(SENDER, Some("+1 555 123 456 7"));

    worker.polish(&mut message);

    let quoted = message.quoted.expect("quote");
    assert_eq!(quoted.sender, SENDER);
    assert_eq!(quoted.sender_name.as_deref(), Some("Current Contact"));
}

#[test]
fn polish_preserves_an_archived_quote_label_for_an_unmapped_lid() {
    const SENDER: &str = "424242@lid";
    let (worker, _events, _inbox, _wa) = receipt_tests::worker();
    let mut message = message_quoting(SENDER, Some("~Archived Sender"));

    worker.polish(&mut message);

    let quoted = message.quoted.expect("quote");
    assert_eq!(quoted.sender, SENDER);
    assert_eq!(quoted.sender_name.as_deref(), Some("~Archived Sender"));
}

/// A group reply quoting a photo whose caption mentions a member by
/// privacy id, as WhatsApp sends it in a group that uses them.
fn reply_quoting_a_lid_mention(listed: bool) -> wa::Message {
    use whatsapp_rust::prelude::MessageField;
    let quoted = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("@987654321012345 looks sharp".into());
            proto.context_info = if listed {
                MessageField::some({
                    let mut proto = wa::ContextInfo::default();
                    proto.mentioned_jid = vec!["987654321012345@lid".into()];
                    proto
                })
            } else {
                MessageField::none()
            };
            proto
        });
        proto
    };
    outgoing_text(
        "agreed".into(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("photo".into());
            proto.participant = Some("15550002222@s.whatsapp.net".into());
            proto.quoted_message = MessageField::some(quoted);
            proto
        }),
        &[],
    )
}

#[test]
fn quoted_privacy_id_mentions_follow_the_summary_to_the_phone_number() {
    const LID: &str = "987654321012345";
    const PN: &str = "15550003333";
    for listed in [true, false] {
        let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
        worker.lid_to_pn.insert(LID.into(), PN.into());
        let quoted = worker
            .quoted_of(&reply_quoting_a_lid_mention(listed))
            .expect("quote");
        assert_eq!(quoted.summary, format!("Photo: @{PN} looks sharp"));
        assert_eq!(
            quoted.mentions,
            vec![MentionRef {
                user: PN.into(),
                id: format!("{PN}@s.whatsapp.net"),
            }],
            "listed: {listed}"
        );
        let named = crate::markup::plain(
            &quoted.summary,
            &[crate::markup::Mention {
                user: quoted.mentions[0].user.clone(),
                name: "Mira".into(),
            }],
        );
        assert_eq!(named, "Photo: @Mira looks sharp");
    }
}

#[test]
fn polish_matches_archived_privacy_id_quote_mentions_to_the_summary() {
    const LID: &str = "987654321012345";
    const PN: &str = "15550003333";
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    let mut message = message_quoting("15550002222@s.whatsapp.net", None);
    if let Some(quoted) = message.quoted.as_mut() {
        quoted.summary = format!("Photo: @{LID} looks sharp");
        quoted.mentions = vec![MentionRef {
            user: LID.into(),
            id: format!("{LID}@lid"),
        }];
    }

    // Before the mapping is known the privacy id still matches itself.
    worker.polish(&mut message);
    let quoted = message.quoted.as_ref().expect("quote");
    assert_eq!(quoted.mentions[0].user, LID);
    assert!(quoted.summary.contains(&format!("@{LID}")));

    worker.lid_to_pn.insert(LID.into(), PN.into());
    worker.polish(&mut message);
    let quoted = message.quoted.expect("quote");
    assert_eq!(quoted.summary, format!("Photo: @{PN} looks sharp"));
    assert_eq!(
        quoted.mentions,
        vec![MentionRef {
            user: PN.into(),
            id: format!("{PN}@s.whatsapp.net"),
        }]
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
fn limited_writer_never_grows_past_its_cap() {
    let mut writer = LimitedWriter::new(Cursor::new(Vec::new()), 3, None);
    writer.write_all(b"abc").expect("writes through the cap");
    let error = writer
        .write_all(b"d")
        .expect_err("rejects bytes past the cap");
    assert_eq!(error.to_string(), ATTACHMENT_LIMIT_ERROR);
    writer.truncate(0).expect("clears a failed attempt");
    writer
        .seek(SeekFrom::Start(0))
        .expect("rewinds after clearing");
    writer.write_all(b"xyz").expect("can retry after clearing");
}

/// Percents the window hears about, in order.
fn heard(events: &std::sync::mpsc::Receiver<Event>) -> Vec<u64> {
    events
        .try_iter()
        .map(|event| match event {
            Event::UploadEnded { id } => id,
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

fn progress(events: std::sync::mpsc::Sender<Event>) -> Progress {
    Progress::new(events, Waker::default(), |percent, _| Event::UploadEnded {
        id: u64::from(percent),
    })
}

/// A file read a byte at a time tells the window each percent once, and a
/// download of unknown length tells it nothing rather than a guess.
#[test]
fn progress_reports_each_percent_once() {
    let (sender, events) = std::sync::mpsc::channel();
    let mut tracked = progress(sender);
    for done in 0..=1000 {
        tracked.report(done, 1000);
    }
    assert_eq!(heard(&events), (0..=100).collect::<Vec<_>>());
    tracked.report(2000, 1000);
    assert!(heard(&events).is_empty(), "past the end stays at 100");
    tracked.report(5, 0);
    assert!(heard(&events).is_empty(), "an unknown size reports nothing");
}

/// A download sink reports how much of the declared length it holds, and
/// a retry that clears it starts again from nothing.
#[test]
fn limited_writer_reports_what_it_holds() {
    let (sender, events) = std::sync::mpsc::channel();
    let mut writer = LimitedWriter::new(Cursor::new(Vec::new()), 100, Some((progress(sender), 4)));
    writer.write_all(b"ab").expect("writes");
    writer.write_all(b"cd").expect("writes");
    assert_eq!(heard(&events), [50, 100]);
    writer.truncate(0).expect("clears a failed attempt");
    writer.seek(SeekFrom::Start(0)).expect("rewinds");
    writer.write_all(b"a").expect("writes again");
    assert_eq!(heard(&events), [25]);
}

/// An upload attempt that resumes at an offset sends the rest of the
/// ciphertext and counts what went before it.
#[test]
fn counted_upload_resumes_at_its_offset() {
    use std::io::Read;
    use whatsapp_rust::wacore::upload::UploadSource;
    let (sender, events) = std::sync::mpsc::channel();
    let source = Counted {
        data: Arc::new(b"abcd".to_vec()),
        progress: Arc::new(std::sync::Mutex::new(progress(sender))),
        gate: UploadGate::default(),
    };
    let mut rest = Vec::new();
    source
        .reader_from(2)
        .expect("reader")
        .read_to_end(&mut rest)
        .expect("reads");
    assert_eq!(rest, b"cd");
    assert_eq!(heard(&events), [100]);
    let mut none = Vec::new();
    source
        .reader_from(9)
        .expect("reader past the end")
        .read_to_end(&mut none)
        .expect("reads nothing");
    assert!(none.is_empty());
}

/// The time left follows the pace so far, and is not guessed in the
/// first second.
#[test]
fn seconds_left_follow_the_pace() {
    let second = Duration::from_secs(1);
    assert_eq!(seconds_left(second / 2, 10, 90), None, "too early");
    assert_eq!(seconds_left(second * 2, 0, 90), None, "nothing moved yet");
    assert_eq!(seconds_left(second * 2, 10, 90), Some(18));
    assert_eq!(seconds_left(second * 2, 30, 1), Some(1), "rounds up");
}

/// Cancelling an upload stops its next read, and an upload that has
/// ended can no longer be found to cancel.
#[test]
fn a_cancelled_upload_stops_reading() {
    use std::io::Read;
    use whatsapp_rust::wacore::upload::UploadSource;
    let (sender, _events) = std::sync::mpsc::channel();
    let gate = UploadGate::default();
    let uploading = Uploading::new(
        sender,
        Waker::default(),
        gate.clone(),
        "1@s.whatsapp.net".into(),
        "a.pdf".into(),
    );
    let source = Counted {
        data: Arc::new(b"abcd".to_vec()),
        progress: Arc::clone(&uploading.progress),
        gate: uploading.gate.clone(),
    };
    let mut reader = source.reader_from(0).expect("reader");
    let mut byte = [0];
    reader
        .read_exact(&mut byte)
        .expect("reads before cancelling");
    assert!(gate.cancel());
    assert!(uploading.cancelled());
    let error = reader.read(&mut byte).expect_err("stops after cancelling");
    assert_eq!(error.to_string(), UPLOAD_CANCELLED);
}

#[test]
fn the_download_deadline_grows_with_the_file() {
    assert_eq!(attachment_deadline(None), ATTACHMENT_TIMEOUT);
    assert_eq!(attachment_deadline(Some(1024)), ATTACHMENT_TIMEOUT);
    // 64 MiB at the slowest allowed rate takes 512 s more.
    assert_eq!(
        attachment_deadline(Some(ATTACHMENT_DOWNLOAD_LIMIT)),
        ATTACHMENT_TIMEOUT + Duration::from_secs(512)
    );
    let video = attachment_deadline(Some(2 * 1024 * 1024 * 1024));
    assert!(video > Duration::from_secs(4 * 60 * 60), "{video:?}");
}

#[test]
fn attachment_limit_rejects_only_oversized_metadata() {
    assert!(!attachment_is_too_large(None));
    assert!(!attachment_is_too_large(Some(ATTACHMENT_DOWNLOAD_LIMIT)));
    assert!(attachment_is_too_large(Some(ATTACHMENT_DOWNLOAD_LIMIT + 1)));
}

#[test]
fn attachment_staging_files_are_hidden_and_exclusive() {
    let directory = std::env::temp_dir().join(format!(
        "cosmiczap-attachment-staging-{}",
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&directory).expect("creates staging directory");
    let destination = directory.join("photo.jpg");
    let (first_path, first) = temporary_attachment_file(&destination).expect("first file");
    let (second_path, second) = temporary_attachment_file(&destination).expect("second file");
    assert_ne!(first_path, second_path);
    assert!(
        first_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with('.')
    );
    assert!(!destination.exists());
    drop((first, second));
    std::fs::write(&destination, b"complete attachment").expect("writes completed file");
    discard_attachment_staging(&directory);
    assert!(!first_path.exists());
    assert!(!second_path.exists());
    assert_eq!(
        std::fs::read(&destination).expect("reads completed file"),
        b"complete attachment"
    );
    std::fs::remove_dir_all(&directory).expect("removes staging directory");
}

#[test]
fn media_paths_keep_document_names_and_map_mimes() {
    let dir = Path::new("/cache");
    let chat = "1@s.whatsapp.net";
    let name = |path: PathBuf| path.file_name().unwrap().to_str().unwrap().to_owned();
    let key = media_key(chat, "ABC", None);
    assert_eq!(key.len(), 2 * MEDIA_KEY_BYTES);
    assert_eq!(
        name(media_path(dir, chat, "ABC", "image/jpeg", None)),
        format!("{key}-1_s_whatsapp_net-ABC.jpg")
    );
    assert_eq!(
        name(media_path(
            dir,
            chat,
            "ABC",
            "application/pdf",
            Some("tax return.pdf")
        )),
        format!("{key}-ABC-tax_return.pdf")
    );
    assert_eq!(
        name(derived_media_path(dir, chat, "ABC", "motion", "video/mp4")),
        format!(
            "{}-1_s_whatsapp_net-ABC-motion.mp4",
            media_key(chat, "ABC", Some("motion"))
        )
    );
    assert_eq!(extension_for("audio/ogg; codecs=opus", None), "ogg");
    assert_eq!(extension_for("application/x-unknown", None), "x-unknown");
}

/// A sender chooses its message ids, and `sanitize` folds everything but
/// letters and digits into `_`: no id, chat or slot it can pick names
/// another message's cached file, which the download would replace.
#[test]
fn a_sender_cannot_name_another_messages_cached_file() {
    let dir = Path::new("/cache");
    let group = "120363000000000000@g.us";
    let peer = "1@s.whatsapp.net";
    let pdf =
        |chat: &str, id: &str| media_path(dir, chat, id, "application/pdf", Some("report.pdf"));
    // The same id and document name, sent in another chat.
    assert_ne!(pdf(group, "3EB0AA"), pdf(peer, "3EB0AA"));
    // Ids that `sanitize` makes alike.
    assert_ne!(pdf(peer, "3EB0-AA"), pdf(peer, "3EB0_AA"));
    let video = |id: &str| media_path(dir, group, id, "video/mp4", None);
    let derived = |slot: &str| derived_media_path(dir, group, "3EB0AA", slot, "video/mp4");
    // A motion photo's clip, an audio sticker's sound or a card's
    // picture, against a message whose id spells it out.
    for slot in ["motion", "audio", "card-0"] {
        for id in [
            format!("3EB0AA-{slot}"),
            format!("3EB0AA_{}", slot.replace('-', "_")),
        ] {
            assert_ne!(derived(slot), video(&id), "{id}");
        }
    }
    assert_ne!(derived("motion"), video("3EB0AA"));
    assert_ne!(derived("card-0"), derived("card-1"));
    // An empty slot is not the message's own file.
    assert_ne!(derived(""), video("3EB0AA"));
    // A document whose id is the chat's readable name, beside an image
    // whose id is the document's key, the document named after the
    // image's key: with the key at different places in the two layouts,
    // both were `1_s_whatsapp_net-{document key}-{image key}.png`.
    let document_id = "1_s_whatsapp_net";
    let image_id = media_key(peer, document_id, None);
    let image = media_path(dir, peer, &image_id, "image/png", None);
    let name = format!("{}.png", media_key(peer, &image_id, None));
    let document = media_path(dir, peer, document_id, "image/png", Some(&name));
    assert_ne!(document, image);
    // The same message always finds its own file again.
    assert_eq!(pdf(group, "3EB0AA"), pdf(group, "3EB0AA"));
}

#[test]
fn documents_keep_their_names_in_the_download_folder() {
    let dir = Path::new("/downloads");
    let named = |name| named_media_path(dir, "application/pdf", name);
    assert_eq!(
        named("Tax return 2026.pdf"),
        Some(PathBuf::from("/downloads/Tax return 2026.pdf"))
    );
    assert_eq!(
        named("Résumé – Ada.PDF"),
        Some(PathBuf::from("/downloads/Résumé – Ada.pdf"))
    );
    assert_eq!(named("notes"), Some(PathBuf::from("/downloads/notes.pdf")));
    assert_eq!(
        named(r"..\..\evil:name?.pdf"),
        Some(PathBuf::from("/downloads/evil_name_.pdf"))
    );
    assert_eq!(
        named("../../.bashrc.pdf"),
        Some(PathBuf::from("/downloads/bashrc.pdf"))
    );
    assert_eq!(
        named("invoice\u{202E}fdp.scr.pdf"),
        Some(PathBuf::from("/downloads/invoice_fdp.scr.pdf"))
    );
    assert_eq!(named("con.pdf"), Some(PathBuf::from("/downloads/_con.pdf")));
    assert_eq!(
        named("COM1.txt.pdf"),
        Some(PathBuf::from("/downloads/_COM1.txt.pdf"))
    );
    assert_eq!(named("..."), None);
    assert_eq!(named(" .pdf"), None);
    let long = "a".repeat(300) + ".pdf";
    let path = named(&long).unwrap();
    assert_eq!(path.file_name().unwrap().len(), 124);
    for hostile in [
        "../x.pdf",
        r"..\x.pdf",
        "/etc/x.pdf",
        r"C:\x.pdf",
        "a/b/c.pdf",
    ] {
        let path = named(hostile).unwrap();
        assert_eq!(path.parent(), Some(dir), "{hostile}");
    }
}

/// Every name a download writes (the file, a numbered copy beside it, and
/// its hidden `.part` staging file) must fit the 255 bytes Linux
/// allow in one name, or the download fails with "File name too long".
#[test]
fn long_document_names_fit_the_file_system() {
    const NAME_MAX: usize = 255;
    let dir = Path::new("/downloads");
    let id = "3EB0C431C26A1916E9A5F2";
    let names = [
        "a".repeat(300) + ".pdf",
        // 3 bytes a character in UTF-8.
        "報告書".repeat(40) + ".pdf",
        // 4 bytes a character in UTF-8.
        "📄".repeat(120) + ".pdf",
    ];
    let mut too_long = Vec::new();
    for name in &names {
        let paths = [
            (
                "cache",
                media_path(dir, "1@s.whatsapp.net", id, "application/pdf", Some(name)),
            ),
            (
                "download folder",
                named_media_path(dir, "application/pdf", name).expect("a name is left"),
            ),
        ];
        for (kind, path) in paths {
            for candidate in [
                path.clone(),
                numbered_path(&path, 999),
                temporary_attachment_path(&numbered_path(&path, 999)),
            ] {
                let bytes = candidate.file_name().unwrap().len();
                if bytes > NAME_MAX {
                    too_long.push(format!(
                        "{kind}: a {}-character name became {bytes} bytes",
                        name.chars().count()
                    ));
                }
            }
        }
    }
    assert!(too_long.is_empty(), "{}", too_long.join("\n"));

    // Cutting never touches the id, so two messages keep two files.
    let long_id = "A".repeat(220);
    for name in [None, Some(names[0].as_str())] {
        let path = |last| {
            media_path(
                dir,
                "1@s.whatsapp.net",
                &format!("{long_id}{last}"),
                "application/pdf",
                name,
            )
        };
        assert_ne!(path('1'), path('2'), "{name:?}");
    }
}

#[test]
fn numbered_copies_follow_the_file_managers() {
    let path = Path::new("/d/report.pdf");
    assert_eq!(numbered_path(path, 0), PathBuf::from("/d/report.pdf"));
    assert_eq!(numbered_path(path, 2), PathBuf::from("/d/report (2).pdf"));
    assert_eq!(
        numbered_path(Path::new("/d/notes"), 1),
        PathBuf::from("/d/notes (1)")
    );
}

#[tokio::test]
async fn a_download_never_replaces_a_file_in_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.pdf");
    std::fs::write(&path, b"mine").unwrap();
    let mut landed = Vec::new();
    for body in [b"first".as_slice(), b"second"] {
        let (temporary, _) = temporary_attachment_file(&path).unwrap();
        std::fs::write(&temporary, body).unwrap();
        landed.push(publish_beside(&temporary, &path).await.unwrap());
        assert!(!temporary.exists());
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    assert_eq!(landed[0], dir.path().join("report (1).pdf"));
    assert_eq!(landed[1], dir.path().join("report (2).pdf"));
    assert_eq!(std::fs::read(&landed[1]).unwrap(), b"second");
}

#[test]
fn media_extensions_reject_path_syntax_and_invalid_values() {
    for extension in [
        "",
        "../",
        "../outside",
        r"..\",
        r"..\outside",
        "/tmp/outside",
        r"\outside",
        "C:outside",
        "C:/outside",
        r"C:\outside",
        r"\\server\share\outside",
        "//server/share/outside",
        "jpg:stream",
        "tar.gz",
        "..jpg",
        ".",
        "..",
        " jpg",
        "jpg ",
        "j pg",
        "jpg\t",
        "jpg\n",
        "jp\0g",
        "pñg",
        "ｐｎｇ",
        "jpg_",
        "12345678901234567",
    ] {
        assert_eq!(safe_extension(extension), "bin", "{extension:?}");
        let mime = format!("application/{extension}");
        assert_eq!(extension_for(&mime, None), "bin", "{mime:?}");
    }
    for mime in ["", "png", "application", "application/"] {
        assert_eq!(extension_for(mime, None), "bin", "{mime:?}");
    }
    for name in [
        "file.",
        "file./outside",
        r"file.\outside",
        r"file.\..\outside",
        "file.C:outside",
        "file.C:/outside",
        r"file.C:\outside",
        r"file.\\host\share",
        "file.jpg:stream",
        "file.jpg ",
        "file.jp g",
        "file.jp\tg",
        "file.jp\ng",
        "file.jp\0g",
        "file.pñg",
        "file.jpg_",
        "file.12345678901234567",
        "file..",
    ] {
        // Invalid filename suffixes must not fall through to a valid MIME.
        assert_eq!(extension_for("image/jpeg", Some(name)), "bin", "{name:?}");
    }
}

#[test]
fn media_extensions_preserve_common_formats_and_length_boundary() {
    for extension in [
        "jpg",
        "jpeg",
        "png",
        "webp",
        "gif",
        "mp4",
        "3gp",
        "ogg",
        "opus",
        "mp3",
        "m4a",
        "aac",
        "wav",
        "pdf",
        "txt",
        "docx",
        "xlsx",
        "zip",
        "x-unknown",
        "1234567890123456",
    ] {
        let uppercase = extension.to_ascii_uppercase();
        assert_eq!(safe_extension(&uppercase), extension);
        assert_eq!(
            extension_for(&format!("application/{uppercase}"), None),
            extension
        );
        assert_eq!(
            extension_for(
                "application/octet-stream",
                Some(&format!("file.{uppercase}"))
            ),
            extension
        );
    }
    // Multiple dots in a document's name are fine; only its last suffix is used.
    assert_eq!(
        extension_for("application/gzip", Some("archive.tar.gz")),
        "gz"
    );
    assert_eq!(extension_for("image/jpeg", Some("no-extension")), "jpg");
}

#[test]
fn media_paths_and_staging_stay_direct_children_for_hostile_metadata() {
    let dir = Path::new("cache").join("media");
    for input in [
        "../",
        "../outside",
        r"..\",
        r"..\outside",
        "/tmp/outside",
        r"C:\outside",
        "C:outside",
        r"\\server\share\outside",
        "jpg:stream",
        "tar.gz",
        "",
        "12345678901234567",
        "pñg",
        "jpg ",
        r"photo.x\..\..\outside",
        "../photo.jpg",
        r"..\photo.jpg",
    ] {
        for name in [None, Some(input)] {
            let path = media_path(&dir, input, input, &format!("image/{input}"), name);
            for candidate in [path.clone(), temporary_attachment_path(&path)] {
                assert_eq!(candidate.parent(), Some(dir.as_path()), "{candidate:?}");
                let relative = candidate.strip_prefix(&dir).unwrap();
                assert_eq!(relative.components().count(), 1);
                // Enforce Windows safety even when these tests run on Unix.
                let filename = relative.to_str().unwrap();
                assert!(
                    filename
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric()
                            || matches!(byte, b'_' | b'-' | b'.')),
                    "{filename:?}"
                );
                assert!(!filename.contains(".."));
                assert!(!filename.ends_with('.'));
            }
            assert_eq!(
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .matches('.')
                    .count(),
                1
            );
        }
    }
}

#[test]
fn classification_covers_text_and_media() {
    let text = wa::Message::text("hello");
    assert_eq!(classify(&text), Some(Content::text("hello")));
    let image = {
        let mut proto = wa::Message::default();
        proto.image_message = whatsapp_rust::prelude::MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("look".into());
            proto.mimetype = Some("image/jpeg".into());
            proto.file_length = Some(10);
            proto.width = Some(4);
            proto.height = Some(3);
            proto.jpeg_thumbnail = Some(vec![0xff, 0xd8]);
            proto
        });
        proto
    };
    match classify(&image) {
        Some(Content::Image { caption, media, .. }) => {
            assert_eq!(caption.as_deref(), Some("look"));
            assert_eq!(media.mime, "image/jpeg");
            assert_eq!((media.width, media.height), (Some(4), Some(3)));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(thumbnail_of(&image), Some(vec![0xff, 0xd8]));
    assert_eq!(classify(&wa::Message::default()), None);
}

#[test]
fn documents_without_pages_carry_no_page_count() {
    let document = |pages| {
        let mut proto = wa::Message::default();
        proto.document_message = whatsapp_rust::prelude::MessageField::some({
            let mut proto = wa::message::DocumentMessage::default();
            proto.file_name = Some("fixture.zip".into());
            proto.page_count = pages;
            proto
        });
        classify(&proto)
    };
    for (sent, kept) in [(Some(0), None), (None, None), (Some(4), Some(4))] {
        match document(sent) {
            Some(Content::Document { pages, .. }) => assert_eq!(pages, kept, "{sent:?}"),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn live_location_is_classified_separately_from_static_location() {
    let live = {
        let mut proto = wa::Message::default();
        proto.live_location_message = MessageField::some({
            let mut proto = wa::message::LiveLocationMessage::default();
            proto.degrees_latitude = Some(51.5074);
            proto.degrees_longitude = Some(-0.1278);
            proto.accuracy_in_meters = Some(24);
            proto.speed_in_mps = Some(1.4);
            proto.degrees_clockwise_from_magnetic_north = Some(90);
            proto.sequence_number = Some(7);
            proto.jpeg_thumbnail = Some(vec![0xff, 0xd8, 0xff]);
            proto
        });
        proto
    };
    match classify(&live) {
        Some(Content::LiveLocation {
            latitude,
            longitude,
            accuracy_m,
            speed_mps,
            heading_deg,
            sequence,
            ended,
            ..
        }) => {
            assert_eq!(latitude, 51.5074);
            assert_eq!(longitude, -0.1278);
            assert_eq!(accuracy_m, Some(24));
            assert_eq!(speed_mps, Some(1.4));
            assert_eq!(heading_deg, Some(90));
            assert_eq!(sequence, 7);
            assert!(!ended);
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(thumbnail_of(&live), Some(vec![0xff, 0xd8, 0xff]));

    let start = {
        let mut proto = wa::Message::default();
        proto.location_message = MessageField::some({
            let mut proto = wa::message::LocationMessage::default();
            proto.degrees_latitude = Some(51.5);
            proto.degrees_longitude = Some(-0.12);
            proto.is_live = Some(true);
            proto
        });
        proto
    };
    assert!(matches!(
        classify(&start),
        Some(Content::LiveLocation {
            sequence: 0,
            ended: false,
            ..
        })
    ));

    let pinned = {
        let mut proto = wa::Message::default();
        proto.location_message = MessageField::some({
            let mut proto = wa::message::LocationMessage::default();
            proto.degrees_latitude = Some(51.5);
            proto.degrees_longitude = Some(-0.12);
            proto.name = Some("Ada's place".into());
            proto
        });
        proto
    };
    assert!(matches!(classify(&pinned), Some(Content::Location { .. })));
}

fn live_position(
    id: &str,
    at: i64,
    sequence: i64,
    latitude: f64,
    quoting: Option<&str>,
) -> (Arc<wa::Message>, MessageInfo) {
    const PEER: &str = super::receipt_tests::PEER;
    let message = {
        let mut proto = wa::Message::default();
        proto.live_location_message = MessageField::some({
            let mut proto = wa::message::LiveLocationMessage::default();
            proto.degrees_latitude = Some(latitude);
            proto.degrees_longitude = Some(-0.12);
            proto.sequence_number = Some(sequence);
            proto.jpeg_thumbnail = Some(vec![sequence as u8]);
            proto.context_info = quoting
                .map(|id| {
                    MessageField::some({
                        let mut proto = wa::ContextInfo::default();
                        proto.stanza_id = Some(id.into());
                        proto
                    })
                })
                .unwrap_or_default();
            proto
        });
        proto
    };
    let info = MessageInfo {
        id: id.into(),
        source: MessageSource {
            chat: PEER.parse().unwrap(),
            sender: PEER.parse().unwrap(),
            ..Default::default()
        },
        timestamp: whatsapp_rust::wacore::time::from_secs(at).unwrap(),
        ..Default::default()
    };
    (Arc::new(message), info)
}

#[test]
fn live_location_positions_move_one_row_per_share() {
    const PEER: &str = super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let start = crate::util::now() - 3_600;
    let ingest = |worker: &mut Worker, position: (Arc<wa::Message>, MessageInfo)| {
        worker.ingest(&position.0, &position.1);
    };
    let rows = |worker: &Worker| worker.archive.messages(PEER, None, 100).unwrap();
    let share = |worker: &Worker| worker.archive.message(PEER, "start").unwrap().unwrap();

    ingest(&mut worker, live_position("start", start, 1, 51.0, None));
    // Positions with ids of their own, named or not, move the share.
    ingest(&mut worker, live_position("p2", start + 60, 2, 51.1, None));
    ingest(
        &mut worker,
        live_position("p3", start + 120, 3, 51.2, Some("start")),
    );
    // A late, older position changes nothing.
    ingest(
        &mut worker,
        live_position("p2-late", start + 130, 2, 51.1, Some("start")),
    );
    assert_eq!(rows(&worker).len(), 1);
    let moved = share(&worker);
    assert_eq!(moved.timestamp, start, "the share keeps its place");
    assert_eq!(moved.thumbnail, Some(vec![3]));
    assert!(matches!(
        moved.content,
        Content::LiveLocation {
            latitude: 51.2,
            sequence: 3,
            updated,
            ..
        } if updated == start + 120
    ));

    // After a long silence, an unnamed position starts a new share.
    ingest(
        &mut worker,
        live_position("again", start + 120 + LIVE_LOCATION_GAP + 1, 1, 52.0, None),
    );
    assert_eq!(rows(&worker).len(), 2);
    assert!(matches!(
        share(&worker).content,
        Content::LiveLocation { latitude: 51.2, .. }
    ));
}

#[test]
fn a_live_location_that_quotes_a_message_does_not_replace_it() {
    const PEER: &str = super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let now = crate::util::now();
    let text = {
        let mut proto = wa::Message::default();
        proto.conversation = Some("where are you?".into());
        proto
    };
    let (_, mut info) = live_position("question", now - 60, 0, 0.0, None);
    info.timestamp = whatsapp_rust::wacore::time::from_secs(now - 60).unwrap();
    worker.ingest(&Arc::new(text), &info);
    let (message, info) = live_position("answer", now, 1, 51.0, Some("question"));
    worker.ingest(&message, &info);
    assert!(matches!(
        worker
            .archive
            .message(PEER, "question")
            .unwrap()
            .unwrap()
            .content,
        Content::Text { .. }
    ));
    assert!(matches!(
        worker
            .archive
            .message(PEER, "answer")
            .unwrap()
            .unwrap()
            .content,
        Content::LiveLocation { .. }
    ));
}

/// What the phone sends linked devices in place of a live location: the
/// content is masked, and only the stanza's `mediatype` says what it is.
fn masked_live_location() -> Arc<wa::Message> {
    Arc::new({
        let mut proto = wa::Message::default();
        proto.placeholder_message = MessageField::some({
            let mut proto = wa::message::PlaceholderMessage::default();
            proto.r#type =
                Some(wa::message::placeholder_message::PlaceholderType::MASK_LINKED_DEVICES);
            proto
        });
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_secret = Some(vec![7; 32]);
            proto
        });
        proto
    })
}

fn live_location_info(id: &str, at: i64, source: MessageSource) -> MessageInfo {
    MessageInfo {
        id: id.into(),
        source,
        timestamp: whatsapp_rust::wacore::time::from_secs(at).unwrap(),
        media_type: Some(EncMediaType::LiveLocation),
        ..Default::default()
    }
}

const GROUP: &str = "120363025246125888@g.us";

/// A contact in a chat, our phone in our own chat, and our phone and a
/// member in a group.
fn live_location_sources(worker: &Worker) -> Vec<(&'static str, MessageSource, String)> {
    const PEER: &str = super::receipt_tests::PEER;
    let me = worker.me();
    let phone: Jid = me.parse().unwrap();
    vec![
        (
            "contact",
            MessageSource {
                chat: PEER.parse().unwrap(),
                sender: PEER.parse().unwrap(),
                ..Default::default()
            },
            PEER.to_owned(),
        ),
        (
            "self",
            MessageSource {
                chat: phone.clone(),
                sender: phone.clone(),
                is_from_me: true,
                recipient: Some(phone.clone()),
                ..Default::default()
            },
            me.clone(),
        ),
        (
            "group-mine",
            MessageSource {
                chat: GROUP.parse().unwrap(),
                sender: phone.clone(),
                is_from_me: true,
                is_group: true,
                ..Default::default()
            },
            GROUP.to_owned(),
        ),
        (
            "group-member",
            MessageSource {
                chat: GROUP.parse().unwrap(),
                sender: PEER.parse().unwrap(),
                is_group: true,
                ..Default::default()
            },
            GROUP.to_owned(),
        ),
    ]
}

#[test]
fn a_masked_live_location_shows_a_bubble_that_points_to_the_phone() {
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let now = crate::util::now();
    for (id, source, chat) in live_location_sources(&worker) {
        let from_me = source.is_from_me;
        worker.ingest(
            &masked_live_location(),
            &live_location_info(id, now - 600, source),
        );
        let stored = worker
            .archive
            .message(&chat, id)
            .unwrap()
            .unwrap_or_else(|| panic!("{id}: no bubble"));
        assert_eq!(
            stored.content,
            Content::PhoneOnly {
                view_once: false,
                live_location: true,
                once: None,
            },
            "{id}"
        );
        assert_eq!(stored.from_me, from_me, "{id}");
        assert!(
            worker
                .archive
                .chats()
                .unwrap()
                .iter()
                .any(|listed| listed.id == chat),
            "{id}: the chat is listed"
        );
    }
}

#[test]
fn a_masked_live_location_keeps_one_bubble_per_share() {
    const PEER: &str = super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let now = crate::util::now();
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    worker.ingest(
        &masked_live_location(),
        &live_location_info("start", now - 600, source()),
    );
    worker.ingest(
        &masked_live_location(),
        &live_location_info("next", now - 540, source()),
    );
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 1);
    // Something said in between ends the share's run of bubbles.
    let mut info = live_location_info("chat", now - 300, source());
    info.media_type = None;
    worker.ingest(
        &Arc::new({
            let mut proto = wa::Message::default();
            proto.conversation = Some("on my way".into());
            proto
        }),
        &info,
    );
    worker.ingest(
        &masked_live_location(),
        &live_location_info("again", now, source()),
    );
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 3);
}

#[test]
fn a_masked_position_marks_the_share_it_cannot_move() {
    const PEER: &str = super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let start = crate::util::now() - 600;
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    let ingest = |worker: &mut Worker, position: (Arc<wa::Message>, MessageInfo)| {
        worker.ingest(&position.0, &position.1);
    };
    // Whether the share's card says the phone holds the newer positions.
    let marked = |worker: &Worker| {
        let share = worker.archive.message(PEER, "start").unwrap().unwrap();
        match share.content {
            Content::LiveLocation { newer_on_phone, .. } => newer_on_phone,
            other => panic!("unexpected {other:?}"),
        }
    };
    // Ada shares where she is, and this device reads the position.
    ingest(&mut worker, live_position("start", start, 1, 51.0, None));
    assert!(!marked(&worker));
    // She moves, and the phone keeps the positions to itself.
    worker.ingest(
        &masked_live_location(),
        &live_location_info("masked", start + 60, source()),
    );
    assert_eq!(worker.archive.messages(PEER, None, 10).unwrap().len(), 1);
    assert!(
        marked(&worker),
        "the card says where the newer positions are"
    );
    // A position this device can read takes the notice back.
    ingest(
        &mut worker,
        live_position("p2", start + 120, 2, 51.1, Some("start")),
    );
    let rows = worker.archive.messages(PEER, None, 10).unwrap();
    assert_eq!(rows.len(), 1, "the share keeps its one row");
    assert!(!marked(&worker));
}

/// A history replay of the position a share started with reclassifies
/// the row the archive already holds, and that fresh classification
/// carries no newer readable position. It must not take back the notice
/// that the phone keeps the newer ones; a share the phone reports as
/// finished does.
#[test]
fn a_history_replay_keeps_the_live_location_notice() {
    const PEER: &str = super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let start = 1_700_000_000;
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    let (message, info) = live_position("start", start, 1, 51.0, None);
    worker.ingest(&message, &info);
    // The phone keeps the positions that follow to itself.
    worker.ingest(
        &masked_live_location(),
        &live_location_info("masked", start + 60, source()),
    );
    let marked = |worker: &Worker| {
        let share = worker.archive.message(PEER, "start").unwrap().unwrap();
        match share.content {
            Content::LiveLocation { newer_on_phone, .. } => newer_on_phone,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(
        marked(&worker),
        "the card says where the newer positions are"
    );
    let replay = |worker: &mut Worker, finished: bool| {
        worker.apply_history(
            ParsedHistory {
                chats: vec![parse_conversation({
                    let mut proto = wa::Conversation::default();
                    proto.id = PEER.into();
                    proto.messages = vec![{
                        let mut proto = wa::HistorySyncMsg::default();
                        proto.message = MessageField::some({
                            let mut proto = wa::WebMessageInfo::default();
                            proto.key = MessageField::some({
                                let mut proto = wa::MessageKey::default();
                                proto.id = Some("start".into());
                                proto.from_me = Some(false);
                                proto.remote_jid = Some(PEER.into());
                                proto
                            });
                            proto.message = MessageField::some({
                                let mut proto = wa::Message::default();
                                proto.live_location_message = MessageField::some({
                                    let mut proto = wa::message::LiveLocationMessage::default();
                                    proto.degrees_latitude = Some(51.0);
                                    proto.degrees_longitude = Some(-0.12);
                                    proto.sequence_number = Some(1);
                                    proto.time_offset = finished.then_some(600);
                                    proto
                                });
                                proto
                            });
                            proto.message_timestamp = Some(start as u64);
                            proto.final_live_location = if finished {
                                MessageField::some({
                                    let mut proto = wa::message::LiveLocationMessage::default();
                                    proto.degrees_latitude = Some(51.0);
                                    proto.degrees_longitude = Some(-0.12);
                                    proto.sequence_number = Some(1);
                                    proto.time_offset = Some(600);
                                    proto
                                })
                            } else {
                                MessageField::default()
                            };
                            proto
                        });
                        proto
                    }];
                    proto
                })],
                push_names: Vec::new(),
                lids: Vec::new(),
                stickers: Vec::new(),
            },
            true,
        );
    };
    // The same unfinished position, replayed.
    replay(&mut worker, false);
    assert!(
        marked(&worker),
        "a replay with no newer readable position keeps the notice"
    );
    // The same position, this time as the share's last one.
    replay(&mut worker, true);
    assert!(
        !marked(&worker),
        "a share the phone reports as finished takes the notice back"
    );
}

/// A masked event that arrives out of order, older than the position the
/// card already shows, says nothing about the positions the phone keeps.
#[test]
fn an_out_of_order_masked_event_does_not_mark_the_card() {
    const PEER: &str = super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let start = crate::util::now() - 600;
    let source = || MessageSource {
        chat: PEER.parse().unwrap(),
        sender: PEER.parse().unwrap(),
        ..Default::default()
    };
    let ingest = |worker: &mut Worker, position: (Arc<wa::Message>, MessageInfo)| {
        worker.ingest(&position.0, &position.1);
    };
    // Ada shares where she is, and this device reads both positions.
    ingest(&mut worker, live_position("start", start, 1, 51.0, None));
    ingest(
        &mut worker,
        live_position("p2", start + 300, 2, 51.1, Some("start")),
    );
    // A masked event from before that position arrives late.
    worker.ingest(
        &masked_live_location(),
        &live_location_info("masked", start + 60, source()),
    );
    let share = worker.archive.message(PEER, "start").unwrap().unwrap();
    assert!(
        matches!(
            share.content,
            Content::LiveLocation {
                newer_on_phone: false,
                updated,
                ..
            } if updated == start + 300
        ),
        "the card keeps the newer readable position: {:?}",
        share.content
    );
}

#[test]
fn other_masked_messages_say_they_are_on_the_phone() {
    const PEER: &str = super::receipt_tests::PEER;
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let mut info = live_location_info(
        "masked",
        crate::util::now(),
        MessageSource {
            chat: PEER.parse().unwrap(),
            sender: PEER.parse().unwrap(),
            ..Default::default()
        },
    );
    info.media_type = None;
    worker.ingest(&masked_live_location(), &info);
    assert_eq!(
        worker
            .archive
            .message(PEER, "masked")
            .unwrap()
            .unwrap()
            .content,
        Content::PhoneOnly {
            view_once: false,
            live_location: false,
            once: None,
        }
    );
}

#[test]
fn a_live_location_from_our_phone_shows_its_card() {
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let now = crate::util::now();
    let live = {
        let mut proto = wa::Message::default();
        proto.live_location_message = MessageField::some({
            let mut proto = wa::message::LiveLocationMessage::default();
            proto.degrees_latitude = Some(41.9028);
            proto.degrees_longitude = Some(12.4964);
            proto.accuracy_in_meters = Some(12);
            proto.sequence_number = Some(1);
            proto.jpeg_thumbnail = Some(vec![0xff, 0xd8]);
            proto
        });
        proto
    };
    for (id, source, chat) in live_location_sources(&worker) {
        // Our phone wraps what it sent for its linked devices.
        let message = if source.is_from_me {
            {
                let mut proto = wa::Message::default();
                proto.device_sent_message = MessageField::some({
                    let mut proto = wa::message::DeviceSentMessage::default();
                    proto.destination_jid = Some(chat.clone());
                    proto.message = MessageField::some({
                        let mut proto = wa::Message::default();
                        proto.ephemeral_message = MessageField::some({
                            let mut proto = wa::message::FutureProofMessage::default();
                            proto.message = MessageField::some(live.clone());
                            proto
                        });
                        proto
                    });
                    proto
                });
                proto
            }
        } else {
            live.clone()
        };
        let mut info = live_location_info(id, now - 60, source);
        info.media_type = None;
        worker.ingest(&Arc::new(message), &info);
        let stored = worker.archive.message(&chat, id).unwrap().unwrap();
        assert!(
            matches!(
                stored.content,
                Content::LiveLocation {
                    latitude: 41.9028,
                    ..
                }
            ),
            "{id}: {:?}",
            stored.content
        );
    }
}

#[test]
fn our_phones_unreadable_messages_leave_a_placeholder() {
    let (mut worker, _events, _inbox, _wa) = super::receipt_tests::worker();
    let now = crate::util::now();
    for (id, source, chat) in live_location_sources(&worker) {
        let from_me = source.is_from_me;
        let mut info = live_location_info(id, now - 60, source);
        info.media_type = None;
        worker.ingest_undecryptable(
            &info,
            wa_events::UnavailableType::Unknown,
            wa_events::DecryptFailMode::Show,
        );
        let stored = worker.archive.message(&chat, id).unwrap().unwrap();
        assert!(
            matches!(stored.content, Content::Unsupported { .. }),
            "{id}"
        );
        assert_eq!(stored.from_me, from_me, "{id}");
    }
    // A copy that names its live location says so, and the real content
    // replaces the placeholder once the phone resends it.
    let me = worker.me();
    let (_, self_chat, _) = live_location_sources(&worker).swap_remove(1);
    worker.ingest_undecryptable(
        &live_location_info("unreadable", now, self_chat.clone()),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Show,
    );
    assert_eq!(
        worker
            .archive
            .message(&me, "unreadable")
            .unwrap()
            .unwrap()
            .content,
        Content::PhoneOnly {
            view_once: false,
            live_location: true,
            once: None,
        }
    );
    let (message, _) = live_position("unreadable", now, 1, 45.0, None);
    let mut info = live_location_info("unreadable", now, self_chat.clone());
    info.unavailable_request_id = Some("pdo".into());
    worker.ingest(&message, &info);
    assert!(matches!(
        worker
            .archive
            .message(&me, "unreadable")
            .unwrap()
            .unwrap()
            .content,
        Content::LiveLocation { latitude: 45.0, .. }
    ));
    // Internal traffic the sender asked not to show stays hidden.
    worker.ingest_undecryptable(
        &live_location_info("hidden", now, self_chat),
        wa_events::UnavailableType::Unknown,
        wa_events::DecryptFailMode::Hide,
    );
    assert!(worker.archive.message(&me, "hidden").unwrap().is_none());
}

#[test]
fn history_reports_a_finished_live_location_as_ended() {
    let last = {
        let mut proto = wa::message::LiveLocationMessage::default();
        proto.degrees_latitude = Some(48.1);
        proto.degrees_longitude = Some(11.6);
        proto.sequence_number = Some(9);
        proto.time_offset = Some(600);
        proto
    };
    let content = finished_live_location(&last, 1_000);
    assert!(matches!(
        content,
        Content::LiveLocation {
            latitude: 48.1,
            sequence: 9,
            ended: true,
            updated: 1_600,
            ..
        }
    ));
}

#[test]
fn round_video_messages_are_marked_as_notes() {
    let clip = {
        let mut proto = wa::message::VideoMessage::default();
        proto.mimetype = Some("video/mp4".into());
        proto.seconds = Some(12);
        proto
    };
    let note = |content: Option<Content>| match content {
        Some(Content::Video { note, seconds, .. }) => {
            assert_eq!(seconds, Some(12));
            note
        }
        other => panic!("unexpected {other:?}"),
    };
    let round = {
        let mut proto = wa::Message::default();
        proto.ptv_message = MessageField::some(clip.clone());
        proto
    };
    assert!(note(classify(&round)));
    let plain = {
        let mut proto = wa::Message::default();
        proto.video_message = MessageField::some(clip);
        proto
    };
    assert!(!note(classify(&plain)));
}

#[test]
fn unsafe_preview_metadata_cannot_launch_a_desktop_handler() {
    let message = {
        let mut proto = wa::Message::default();
        proto.extended_text_message = MessageField::some({
            let mut proto = wa::message::ExtendedTextMessage::default();
            proto.text = Some("Read this".into());
            proto.matched_text = Some("file:///fixture.exe".into());
            proto.title = Some("An ordinary title".into());
            proto
        });
        proto
    };
    assert!(matches!(
        classify(&message),
        Some(Content::Text { preview: None, .. })
    ));
}

#[test]
fn the_video_half_of_a_motion_photo_is_not_a_message() {
    let child = |association_type| {
        let mut proto = wa::Message::default();
        proto.associated_child_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some({
                let mut proto = wa::Message::default();
                proto.video_message = MessageField::some({
                    let mut proto = wa::message::VideoMessage::default();
                    proto.mimetype = Some("video/mp4".into());
                    proto
                });
                proto
            });
            proto
        });
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_association = MessageField::some({
                let mut proto = wa::MessageAssociation::default();
                proto.association_type = Some(association_type);
                proto
            });
            proto
        });
        proto
    };
    use wa::message_association::AssociationType;
    assert_eq!(classify(&child(AssociationType::MOTION_PHOTO)), None);
    // Without the photo's id there is nothing to attach the clip to.
    assert_eq!(motion_clip(&child(AssociationType::MOTION_PHOTO)), None);
    let mut clip = child(AssociationType::MOTION_PHOTO);
    clip.message_context_info
        .as_option_mut()
        .and_then(|context| context.message_association.as_option_mut())
        .unwrap()
        .parent_message_key = MessageField::some({
        let mut proto = wa::MessageKey::default();
        proto.id = Some("photo".into());
        proto
    });
    assert_eq!(
        motion_clip(&clip).map(|(parent, _)| parent).as_deref(),
        Some("photo")
    );
    assert!(matches!(
        classify(&child(AssociationType::MEDIA_ALBUM)),
        Some(Content::Unsupported { .. })
    ));
}

/// Someone mentioning the group in their status sends the group a notice
/// the phone shows no message for, so it is not one here either (#595).
#[test]
fn a_group_status_mention_is_not_a_message() {
    let mut proto = wa::Message::default();
    proto.group_status_mention_message = MessageField::some({
        let mut proto = wa::message::FutureProofMessage::default();
        proto.message = MessageField::some(wa::Message::default());
        proto
    });
    assert_eq!(classify(&proto), None);
}

#[test]
fn the_hd_copy_of_a_photo_or_video_is_not_a_message() {
    use wa::context_info::PairedMediaType;
    use wa::message_association::AssociationType;
    let copy = |association_type: Option<AssociationType>, video: bool| {
        let mut proto = wa::Message::default();
        proto.associated_child_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some({
                let mut proto = wa::Message::default();
                if video {
                    proto.video_message = MessageField::some({
                        let mut proto = wa::message::VideoMessage::default();
                        proto.mimetype = Some("video/mp4".into());
                        proto
                    });
                } else {
                    proto.image_message = MessageField::some({
                        let mut proto = wa::message::ImageMessage::default();
                        proto.mimetype = Some("image/jpeg".into());
                        proto
                    });
                }
                proto
            });
            proto
        });
        proto.message_context_info = MessageField::some({
            let mut proto = wa::MessageContextInfo::default();
            proto.message_association = MessageField::some({
                let mut proto = wa::MessageAssociation::default();
                proto.association_type = association_type;
                proto
            });
            proto
        });
        proto
    };
    assert_eq!(
        classify(&copy(Some(AssociationType::HD_IMAGE_DUAL_UPLOAD), false)),
        None
    );
    assert_eq!(
        classify(&copy(Some(AssociationType::HD_VIDEO_DUAL_UPLOAD), true)),
        None
    );
    assert_eq!(
        classify(&copy(Some(AssociationType::HEVC_VIDEO_DUAL_UPLOAD), true)),
        None
    );
    // A copy that names no association is still known by its media.
    let mut paired = copy(None, false);
    paired
        .associated_child_message
        .as_option_mut()
        .and_then(|wrapper| wrapper.message.as_option_mut())
        .and_then(|child| child.image_message.as_option_mut())
        .unwrap()
        .context_info = MessageField::some({
        let mut context = wa::ContextInfo::default();
        context.paired_media_type = Some(PairedMediaType::HD_IMAGE_CHILD);
        context
    });
    assert_eq!(classify(&paired), None);
    assert!(matches!(
        classify(&copy(None, false)),
        Some(Content::Unsupported { .. })
    ));
}

#[tokio::test]
async fn newsletter_sends_are_rejected_before_reaching_the_client() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker
        .handle_command(Command::SendText {
            chat: "fixture@newsletter".into(),
            text: "Fixture".into(),
            quoting: None,
            mentions: Vec::new(),
            preview: None,
        })
        .await;
    assert!(matches!(events.try_recv().unwrap(), Event::Error(_)));
}

#[tokio::test]
async fn channel_mutes_from_the_server_mirror_into_the_archive() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const MUTED: &str = "1@newsletter";
    const UNMUTED: &str = "2@newsletter";
    worker.archive.ensure_chat(MUTED, "Muted").unwrap();
    worker.archive.ensure_chat(UNMUTED, "Unmuted").unwrap();
    worker.archive.set_muted(UNMUTED, Some(0)).unwrap();
    worker
        .handle_command(Command::ChannelMutes(vec![
            (MUTED.into(), true),
            (UNMUTED.into(), false),
            ("unknown@newsletter".into(), true),
        ]))
        .await;
    let now = crate::util::now();
    assert!(worker.archive.chat(MUTED).unwrap().unwrap().muted(now));
    assert!(!worker.archive.chat(UNMUTED).unwrap().unwrap().muted(now));
    assert!(worker.archive.chat("unknown@newsletter").unwrap().is_none());
}

#[tokio::test]
async fn channel_names_from_the_server_replace_the_bare_id_and_stay() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const CHANNEL: &str = "120363000000000001@newsletter";
    worker
        .archive
        .ensure_chat(CHANNEL, &fallback_name(CHANNEL))
        .unwrap();
    worker
        .handle_command(Command::ChannelNames {
            generation: worker.channel_list_generation,
            names: vec![
                (CHANNEL.into(), "Fixture news".into()),
                ("unknown@newsletter".into(), "Elsewhere".into()),
            ],
        })
        .await;
    let name = |worker: &Worker| worker.archive.chat(CHANNEL).unwrap().unwrap().name;
    assert_eq!(name(&worker), "Fixture news");
    assert!(worker.archive.chat("unknown@newsletter").unwrap().is_none());
    // A later message or contact update must not put the id back.
    worker.ensure_chat(CHANNEL, None);
    worker.refresh_chat_name(CHANNEL);
    assert_eq!(name(&worker), "Fixture news");
}

#[tokio::test]
async fn empty_channels_we_do_not_follow_are_dropped() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const FOLLOWED: &str = "1@newsletter";
    const EMPTY: &str = "2@newsletter";
    const ACTIVE: &str = "3@newsletter";
    const GROUP: &str = "1-2@g.us";
    for id in [FOLLOWED, EMPTY, ACTIVE, GROUP] {
        worker.archive.ensure_chat(id, &fallback_name(id)).unwrap();
    }
    worker
        .archive
        .touch_activity(ACTIVE, 1_700_000_000)
        .unwrap();
    const UNNAMED: &str = "4@newsletter";
    worker
        .archive
        .ensure_chat(UNNAMED, &fallback_name(UNNAMED))
        .unwrap();
    worker
        .handle_command(Command::ChannelNames {
            generation: worker.channel_list_generation,
            names: vec![
                (FOLLOWED.into(), "Fixture news".into()),
                (UNNAMED.into(), " ".into()),
            ],
        })
        .await;
    let kept = |id| worker.archive.chat(id).unwrap().is_some();
    assert!(kept(FOLLOWED));
    assert!(kept(UNNAMED), "a followed channel without a name stays");
    assert_eq!(
        worker.archive.chat(UNNAMED).unwrap().unwrap().name,
        fallback_name(UNNAMED),
        "a blank name renames nothing"
    );
    assert!(!kept(EMPTY), "an empty channel we do not follow goes");
    assert!(kept(ACTIVE), "a channel that held messages stays");
    assert!(kept(GROUP), "only channels are affected");
}

#[tokio::test]
async fn an_earlier_connection_channel_list_changes_nothing() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const CHANNEL: &str = "1@newsletter";
    const EMPTY: &str = "2@newsletter";
    worker
        .archive
        .ensure_chat(CHANNEL, &fallback_name(CHANNEL))
        .unwrap();
    worker
        .archive
        .ensure_chat(EMPTY, &fallback_name(EMPTY))
        .unwrap();
    let stale = worker.channel_list_generation;
    worker.channel_list_generation = stale.wrapping_add(1);
    worker
        .handle_command(Command::ChannelNames {
            generation: stale,
            names: vec![(CHANNEL.into(), "Old name".into())],
        })
        .await;
    assert_eq!(
        worker.archive.chat(CHANNEL).unwrap().unwrap().name,
        fallback_name(CHANNEL)
    );
    assert!(worker.archive.chat(EMPTY).unwrap().is_some());
}

fn unconfirmed(worker: &mut Worker) {
    worker.privacy_ready = false;
    worker.privacy_confirmed = false;
    worker.privacy_reveal_at = Some(Instant::now() + PRIVACY_GRACE);
}

#[test]
fn privacy_recovery_hides_content_until_a_successful_replay() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    unconfirmed(&mut worker);
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    worker.emit_chats();
    assert!(events.try_recv().is_err());
    worker.archive.set_locked_at(PEER, true, 100).unwrap();
    worker.preferences_recovered(0, true, true);
    assert!(worker.privacy_ready);
    assert!(worker.privacy_confirmed);
    assert_eq!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .as_deref(),
        Some("complete")
    );
    let chats = events
        .try_iter()
        .find_map(|event| match event {
            Event::Chats(chats) => Some(chats),
            _ => None,
        })
        .unwrap();
    assert!(chats[0].locked);
}

/// A call that arrives while the lock state is unknown waits, then rings once it is known.
///
/// Emitting it during recovery would take the window with a chat the interface cannot yet
/// judge private, naming a hidden caller. It is withheld instead and re-sent by
/// `reveal_private_content`, so the call still rings rather than being dropped for the whole
/// recovery.
#[test]
fn a_call_withheld_during_privacy_recovery_rings_once_the_locks_are_known() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let call = crate::calls::Call::test_snapshot(PEER);
    let update = call.update();
    worker.call = Some(calls::CallRuntime::new(call, None));
    unconfirmed(&mut worker);
    // The update is withheld: the chat's lock state is not known yet.
    worker.emit(Event::Call(Box::new(update)));
    assert!(events.try_recv().is_err(), "the call waits for the locks");
    // Recovery completes and re-sends it, so a call that arrived mid-recovery still rings.
    worker.preferences_recovered(0, true, true);
    assert!(worker.privacy_ready);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Call(_))),
        "the withheld call is re-sent once the locks are known"
    );
}

/// The Calls page cannot tell a locked chat's calls apart before the
/// locks are known, so the list waits and follows the chats.
#[test]
fn the_call_list_waits_until_lock_state_is_confirmed() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.emit_call_log();
    assert!(events.try_recv().is_err(), "the calls wait for the locks");
    worker.preferences_recovered(0, true, true);
    let sent: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Chats(_) => Some("chats"),
            Event::CallLog { .. } => Some("calls"),
            _ => None,
        })
        .collect();
    assert_eq!(sent, ["chats", "calls"]);
}

/// An album carries private thumbnails and paths, so it waits for the
/// same authorized replay the rest of the archive content waits for.
#[test]
fn an_album_is_withheld_until_lock_state_is_confirmed() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    let row = Message {
        chat: PEER.into(),
        ..receipt_tests::own_message("photo", 100)
    };
    worker.archive.insert_message(&row, None).unwrap();
    unconfirmed(&mut worker);
    worker.emit_chat_media(PEER.into(), None);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ChatMedia { .. })),
        "no album is sent while lock state is unknown"
    );
    worker.preferences_recovered(0, false, false);
    worker.emit_chat_media(PEER.into(), None);
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::ChatMedia { .. })),
        "the album arrives once lock state is confirmed"
    );
}
/// A chat opened while lock state was still being recovered asked for its
/// messages once; the answer was withheld, and the interface never asked
/// again, so the chat stayed empty until a new message came in (#180).
#[test]
fn transcript_reads_withheld_during_privacy_recovery_are_answered_once_shown() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const GROUP: &str = "120363000000000001@g.us";
    worker.archive.ensure_chat(GROUP, "Fixture group").unwrap();
    for (id, timestamp) in [("first", 100), ("second", 200), ("third", 300)] {
        let row = Message {
            chat: GROUP.into(),
            ..receipt_tests::own_message(id, timestamp)
        };
        worker.archive.insert_message(&row, None).unwrap();
    }
    unconfirmed(&mut worker);
    worker.load_chat(GROUP.into(), None);
    worker.load_chat(GROUP.into(), Some((300, "third".into())));
    worker.load_until(GROUP.into(), "first".into(), (200, "second".into()));
    // Asking twice keeps one read.
    worker.load_chat(GROUP.into(), None);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::Messages { .. })),
        "nothing private is sent while lock state is unknown"
    );
    worker.preferences_recovered(0, false, false);
    let pages: Vec<(Vec<String>, bool)> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::Messages {
                chat,
                messages,
                older,
                ..
            } if chat == GROUP => Some((
                messages.into_iter().map(|message| message.id).collect(),
                older,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        pages,
        vec![
            (vec!["first".into(), "second".into(), "third".into()], false),
            (vec!["first".into(), "second".into()], true),
            (vec!["first".into()], true),
        ]
    );
    assert!(worker.withheld_pages.is_empty());
}

/// The info panel's listing is private content too: asked for while
/// lock state is unknown, it is answered once content is shown, so the
/// panel does not wait forever (as the transcript did in #180).
#[test]
fn media_listings_withheld_during_privacy_recovery_are_answered_once_shown() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    unconfirmed(&mut worker);
    worker.load_chat_media(PEER.into(), 7);
    worker.load_chat_media(PEER.into(), 7);
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, Event::ChatShared { .. })),
        "nothing private is sent while lock state is unknown"
    );
    worker.preferences_recovered(0, false, false);
    let answered: Vec<u64> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::ChatShared { request, result } => {
                assert_eq!(result.expect("listed").chat, PEER);
                Some(request)
            }
            _ => None,
        })
        .collect();
    assert_eq!(answered, [7], "asked twice, answered once");
    assert!(worker.withheld_pages.is_empty());
}

/// History toward a replied message that cannot be read answers with
/// one event that carries the error: the chat stops waiting for older
/// history, and the jump that asked hears that error and nothing else,
/// however the window's frames split the events.
#[test]
fn a_failed_read_toward_a_message_answers_with_its_error_in_one_event() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const GROUP: &str = "120363000000000001@g.us";
    worker.archive.ensure_chat(GROUP, "Fixture group").unwrap();
    for (id, timestamp) in [("first", 100), ("second", 200), ("third", 300)] {
        let row = Message {
            chat: GROUP.into(),
            ..receipt_tests::own_message(id, timestamp)
        };
        worker.archive.insert_message(&row, None).unwrap();
    }
    // The target reads; a message between it and the page does not.
    worker
        .archive
        .execute_for_tests("UPDATE messages SET content = x'00' WHERE id = 'second'");
    let _: Vec<_> = events.try_iter().collect();
    for (id, unread) in [
        ("first", "Could not read the chat"),
        ("gone", "This message is not stored on this computer"),
    ] {
        worker.load_until(GROUP.into(), id.into(), (300, "third".into()));
        let answer: Vec<String> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::Messages { chat, .. } if chat == GROUP => Some("page".to_owned()),
                Event::HistoryUnavailable { chat, error } if chat == GROUP => Some(error),
                Event::Error(error) => Some(format!("separate error: {error}")),
                _ => None,
            })
            .collect();
        assert_eq!(answer.len(), 1, "{id}: {answer:?}");
        assert!(answer[0].starts_with(unread), "{id}: {answer:?}");
    }
}

#[test]
fn failed_privacy_recovery_shows_known_state_and_keeps_retrying() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    const PEER: &str = "fixture@s.whatsapp.net";
    unconfirmed(&mut worker);
    worker.archive.ensure_chat(PEER, "Fixture").unwrap();
    worker.archive.set_locked_at(PEER, true, 100).unwrap();
    worker.preferences_recovered(0, false, false);
    assert!(worker.privacy_ready);
    assert!(!worker.privacy_confirmed);
    assert!(worker.privacy_retry > Instant::now());
    assert!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .is_none()
    );
    let events: Vec<_> = events.try_iter().collect();
    let chats = events
        .iter()
        .find_map(|event| match event {
            Event::Chats(chats) => Some(chats),
            _ => None,
        })
        .unwrap();
    assert!(chats[0].locked);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Info(_)))
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Syncing(true)))
    );
    // A second failure warns no further.
    worker.preferences_recovered(0, false, false);
    assert_eq!(worker.privacy_attempts, 2);
}

#[test]
fn partial_settings_recovery_confirms_locks_but_retries_next_start() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.preferences_recovered(0, true, false);
    assert!(worker.privacy_ready);
    assert!(worker.privacy_confirmed);
    assert!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .is_none()
    );
}

#[test]
fn unconfirmed_privacy_shows_content_after_the_grace_period() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.reveal_unconfirmed_after_grace();
    assert!(!worker.privacy_ready);
    assert!(events.try_recv().is_err());
    worker.privacy_reveal_at = Some(Instant::now());
    worker.reveal_unconfirmed_after_grace();
    assert!(worker.privacy_ready);
    assert!(worker.privacy_reveal_at.is_none());
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, Event::Info(_)))
    );
}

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
    assert!(worker.presence_waiting.contains(CHAT));
    assert!(!worker.presence_subscribed.contains(CHAT));

    // Connected to the worker but not on the wire: the request fails.
    worker.status = LinkStatus::Connected;
    worker.load_chat(CHAT.into(), None);
    assert!(worker.presence_subscribed.contains(CHAT));
    worker.presence_waiting.clear();
    let event = tokio::time::timeout(Duration::from_secs(1), wa_events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        &event,
        RuntimeEvent::PresenceNotSubscribed { chat } if chat == CHAT
    ));
    worker.runtime_event(event).await;
    assert!(worker.presence_waiting.contains(CHAT));
    assert!(!worker.presence_subscribed.contains(CHAT));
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
    worker.online_wanted = true;
    worker.online_sent = Some(true);
    worker.push_name_synced();
    assert!(
        worker.presence_in_flight,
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
    assert_eq!(worker.online_sent, None, "failed sends are not recorded");

    worker.set_online(true);
    assert!(
        worker.presence_in_flight,
        "repeating the wanted state retries an unsuccessful announcement"
    );

    worker.push_name_synced();
    assert!(worker.presence_refresh_pending);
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
        worker.presence_in_flight,
        "push-name sync reannounces after an overlapping presence request"
    );
    assert!(!worker.presence_refresh_pending);
}

#[test]
fn leaving_the_window_waits_before_going_unavailable() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.set_online(true);
    worker.set_online(false);
    assert!(!worker.unavailable_due());
    worker.online_changed = Instant::now() - PRESENCE_LINGER;
    worker.set_online(false);
    assert!(
        worker.unavailable_due(),
        "repeating the same state does not restart the wait"
    );
    worker.online_sent = Some(false);
    assert!(!worker.unavailable_due(), "announced once per connection");
    worker.set_online(true);
    assert!(!worker.unavailable_due());
}

#[test]
fn an_account_without_about_text_loads_none() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    worker.archive.set_meta("me_about", "").unwrap();
    worker.load_state();
    assert_eq!(worker.me_about, None);
    worker.archive.set_meta("me_about", "Busy").unwrap();
    worker.load_state();
    assert_eq!(worker.me_about.as_deref(), Some("Busy"));
}

#[tokio::test]
async fn a_saved_profile_updates_our_name_and_about() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker
        .handle_command(Command::ProfileSaved {
            name: Some("Carmine".into()),
            about: Some("Busy".into()),
            picture: false,
        })
        .await;
    assert_eq!(worker.me_name.as_deref(), Some("Carmine"));
    assert_eq!(worker.me_about.as_deref(), Some("Busy"));
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::Me { name: Some(name), about: Some(about), .. }
            if name == "Carmine" && about == "Busy"
    )));
    // Clearing the About keeps the name.
    worker
        .handle_command(Command::ProfileSaved {
            name: None,
            about: Some(String::new()),
            picture: false,
        })
        .await;
    assert_eq!(worker.me_name.as_deref(), Some("Carmine"));
    assert_eq!(worker.me_about, None);
    assert_eq!(
        worker.archive.meta("me_about").unwrap().as_deref(),
        Some("")
    );
}

/// The worker keeps a language the interface sends it later, for the
/// words it shows on its own: toasts, file dialog titles and failure
/// texts. It starts in the interface's language (`Backend::spawn`).
#[tokio::test]
async fn the_worker_keeps_the_interface_language() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    assert_eq!(worker.locale, crate::i18n::Locale::default());
    worker
        .handle_command(Command::SetLocale(crate::i18n::Locale::Dutch))
        .await;
    assert_eq!(worker.locale, crate::i18n::Locale::Dutch);
}

/// A toast is said in the language the worker keeps, which is the
/// interface's. No catalog has these sentences yet, so the lookup
/// answers English until one has them.
#[tokio::test]
async fn a_toast_is_said_in_the_workers_language() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.locale = crate::i18n::Locale::Dutch;
    worker
        .handle_command(Command::PairWithPhone("+12025550123".to_owned()))
        .await;
    let said: Vec<String> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Error(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [
            crate::i18n::gettext(crate::i18n::Locale::Dutch, "Not connected to WhatsApp yet")
                .into_owned()
        ]
    );
}

/// What the picture editor reports of a picture, read or written, is
/// said in the worker's language before it reaches the window, where it
/// is shown as it comes: through the words a sticker's failure goes
/// through, and anything else passed on as it was.
#[test]
fn a_picture_edit_s_failure_is_said_in_the_workers_language() {
    let source = shipped_worker_source();
    for arm in [
        "Command::PictureInspected { target, result } => {",
        "Command::PictureEdited { target, result } => {",
    ] {
        let said = source
            .split(arm)
            .nth(1)
            .and_then(|rest| rest.split("\n            }\n").next())
            .unwrap_or_default();
        assert!(
            said.contains("sticker_failure(self.locale, &error)"),
            "{arm} does not say the failure in the worker's language: {said}"
        );
    }
    let locale = crate::i18n::Locale::Dutch;
    let written = "This picture could not be read: not an image";
    assert_eq!(
        sticker_failure(locale, written),
        crate::i18n::gettext(locale, "This picture could not be read: {error}")
            .replace("{error}", "not an image")
    );
    assert_eq!(sticker_failure(locale, "not an image"), "not an image");
}

/// Every toast the worker writes itself is asked for in its language
/// where it is written, so extraction finds it: no catalog translates
/// these yet, and the template is regenerated on main. Not these: an
/// error passed on as WhatsApp wrote it, a sentence asked for on the line
/// above or inside a helper that takes the language, and the sentences
/// the window translates where it receives them (`App`'s `Event::Error`
/// arm).
#[test]
fn every_toast_the_worker_writes_is_asked_for_in_its_language() {
    const PASSED_ON: [&str; 15] = [
        // An error passed on as WhatsApp wrote it.
        "error",
        "error.to_string()",
        "error.clone()",
        // Asked for on the line above, or inside a helper that takes the language.
        "saved_words",
        "failure_text(self.locale,&error)",
        "sticker_failure(self.locale,&error)",
        "group_edit_refusal_text(self.locale)",
        "group_refusal_text(self.locale,&refusal)",
        // The window translates these where it receives them.
        "\"This chat already has three pinned messages\".to_owned()",
        "calls::CALL_LINKS_OFF.to_owned()",
        "\"Unblock this contact to call them.\".into()",
        "\"Unblock this contact to send messages.\".into()",
        "\"Only admins can change disappearing messages.\".to_owned()",
        "\"Connect to WhatsApp to change disappearing messages.\".to_owned()",
        "\"Could not change disappearing messages.\".to_owned()",
    ];

    /// The index of the parenthesis closing the one at `open`, skipping
    /// string literals.
    fn closing(text: &str, open: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let (mut depth, mut at) = (0usize, open);
        while at < bytes.len() {
            match bytes[at] {
                b'"' => {
                    at += 1;
                    while at < bytes.len() && bytes[at] != b'"' {
                        at += if bytes[at] == b'\\' { 2 } else { 1 };
                    }
                }
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(at);
                    }
                }
                _ => {}
            }
            at += 1;
        }
        None
    }

    /// The same text with the whitespace outside its string literals gone,
    /// so line breaks do not matter.
    fn squeezed(text: &str) -> String {
        let (mut out, mut quoted) = (String::new(), false);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => quoted = !quoted,
                '\\' if quoted => out.extend(chars.next()),
                c if quoted || !c.is_whitespace() => {}
                _ => continue,
            }
            out.push(c);
        }
        out
    }

    /// Each toast of `source`'s shipped part (before its first test
    /// module) that is neither asked for here nor passed on, with its line.
    fn shown_as_is(source: &str, passed_on: &[&str]) -> Vec<String> {
        let source = source.replace("\r\n", "\n");
        let lines: Vec<&str> = source.lines().collect();
        // `#[cfg(test)]` over `mod x {` starts the tests; a `mod x;` does not.
        let cut = lines
            .windows(2)
            .position(|pair| {
                pair[0].trim_end() == "#[cfg(test)]"
                    && pair[1].trim().starts_with("mod ")
                    && pair[1].trim_end().ends_with('{')
            })
            .map_or(source.len(), |index| {
                lines[..index].iter().map(|line| line.len() + 1).sum()
            });
        let shipped = &source[..cut];
        let mut bare = Vec::new();
        for head in ["Event::Error(", "Event::Info("] {
            let mut from = 0;
            while let Some(found) = shipped[from..].find(head) {
                let open = from + found + head.len() - 1;
                from = open + 1;
                // A comment may name the call.
                let line_start = shipped[..open].rfind('\n').map_or(0, |n| n + 1);
                let Some(close) = closing(shipped, open) else {
                    continue;
                };
                let argument = squeezed(&shipped[open + 1..close]);
                let argument = argument.trim_end_matches(',');
                let commented = shipped[line_start..open].contains("//");
                if !commented && !argument.contains("gettext(") && !passed_on.contains(&argument) {
                    let line = shipped[..open].matches('\n').count() + 1;
                    bare.push(format!("{line}: {argument}"));
                }
            }
        }
        bare
    }

    let mut folders = vec![std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/backend"
    ))];
    let mut bare = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("the backend's sources") {
            let path = entry.expect("an entry").path();
            if is_test_source(&path) {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = std::fs::read_to_string(&path).expect("a source");
                bare.extend(
                    shown_as_is(&source, &PASSED_ON)
                        .into_iter()
                        .map(|said| format!("{}: {said}", path.display())),
                );
            }
        }
    }
    assert!(
        bare.is_empty(),
        "toasts handed over as they are written:\n{}",
        bare.join("\n")
    );
}

/// A download's or a send's own failure is said in the worker's language
/// on its way to the window, and what WhatsApp or the system wrote is
/// passed on as it came.
#[test]
fn a_failures_own_words_are_said_in_the_workers_language() {
    let (worker, _events, _, _) = receipt_tests::worker();
    assert_eq!(
        failure_text(worker.locale, "Download timed out"),
        crate::i18n::gettext(worker.locale, "Download timed out")
    );
    assert_eq!(
        failure_text(worker.locale, ATTACHMENT_LIMIT_ERROR),
        crate::i18n::gettext(
            worker.locale,
            "This attachment is larger than the 64 MiB automatic download limit"
        )
    );
    let written = "No such file or directory (os error 2)";
    assert_eq!(failure_text(worker.locale, written), written);
}

/// An invite link's failure names its kind, never WhatsApp's words, and
/// names it in the worker's language.
#[test]
fn an_invite_links_failure_names_its_kind_in_the_workers_language() {
    let locale = crate::i18n::Locale::Dutch;
    let cases = [
        (
            "code=401, text='not-authorized'",
            "This link was reset or you are not allowed to join.",
        ),
        (
            "item-not-found",
            "This invite link is invalid or has been reset.",
        ),
        ("code=410, text='gone'", "This invite link has expired."),
        (
            "code=409, text='conflict'",
            "You are already in this group.",
        ),
        ("code=406, text='full'", "This group is full."),
        (
            "code=500, text='server error'",
            "WhatsApp could not open this invite link. Try again later.",
        ),
    ];
    for (written, said) in cases {
        assert_eq!(
            invite_error(locale, written),
            crate::i18n::gettext(locale, said),
            "{written}"
        );
    }
}

/// A poll refused before it is sent says why in the worker's language.
#[tokio::test]
async fn a_poll_refused_before_it_is_sent_says_why_in_the_workers_language() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.locale = crate::i18n::Locale::Dutch;
    worker
        .handle_command(Command::CreatePoll {
            chat: "120363000000000001@g.us".into(),
            draft: crate::model::PollDraft {
                question: "Where?".into(),
                options: vec!["Here".into(), "There".into()],
                multiple: false,
            },
        })
        .await;
    let said: Vec<Option<String>> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::PollCreated { error, .. } => Some(error),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [Some(
            crate::i18n::gettext(crate::i18n::Locale::Dutch, "Not connected to WhatsApp")
                .into_owned()
        )]
    );
}

/// A reason a deep helper writes is said in the worker's language, whole
/// or around the system's words, and each link of a failure's chain on
/// its own. Anything else is passed on as it came.
#[test]
fn a_deep_helpers_reason_is_said_in_the_workers_language() {
    let locale = crate::i18n::Locale::Dutch;
    assert_eq!(
        sticker_failure(locale, "A pack needs a name"),
        crate::i18n::gettext(locale, "A pack needs a name")
    );
    assert_eq!(
        sticker_failure(locale, "Could not open the file: access denied"),
        crate::i18n::gettext(locale, "Could not open the file: {error}")
            .replace("{error}", "access denied")
    );
    assert_eq!(sticker_failure(locale, "access denied"), "access denied");
    let error = anyhow::Error::new(std::io::Error::other("locked"))
        .context("Unlock your OS keyring and restart CosmicZap")
        .context("The OS keyring could not open CosmicZap's archive key");
    assert_eq!(
        archive_failure(locale, &error),
        [
            crate::i18n::gettext(
                locale,
                "The OS keyring could not open CosmicZap's archive key",
            )
            .into_owned(),
            crate::i18n::gettext(locale, "Unlock your OS keyring and restart CosmicZap")
                .into_owned(),
            "locked".to_owned(),
        ]
        .join(": ")
    );
}

/// Every sentence the archive, the keyring and the sticker and picture
/// helpers write is one the worker says in its language where it reaches
/// the window: they name their reasons in English, and a new one fails
/// here until the worker knows it.
#[test]
fn every_reason_a_deep_helper_writes_is_said_in_the_workers_language() {
    /// The string literals of a source's shipped part: comments,
    /// constants and byte strings left out.
    fn literals(source: &str) -> Vec<String> {
        let source = source.replace("\r\n", "\n");
        let lines: Vec<&str> = source.lines().collect();
        let cut = lines
            .windows(2)
            .position(|pair| {
                pair[0].trim_end() == "#[cfg(test)]"
                    && pair[1].trim().starts_with("mod ")
                    && pair[1].trim_end().ends_with('{')
            })
            .map_or(source.len(), |index| {
                lines[..index].iter().map(|line| line.len() + 1).sum()
            });
        let (mut found, mut literal, mut open, mut skipped) =
            (Vec::new(), String::new(), false, false);
        for line in source[..cut].lines() {
            let constant = line.trim_start().starts_with("const ");
            let mut previous = ' ';
            let mut chars = line.chars().peekable();
            while let Some(c) = chars.next() {
                if open {
                    match c {
                        '\\' => literal.extend(chars.next()),
                        '"' => {
                            open = false;
                            if skipped {
                                skipped = false;
                                literal.clear();
                            } else {
                                found.push(std::mem::take(&mut literal));
                            }
                        }
                        _ => literal.push(c),
                    }
                } else if c == '"' {
                    open = true;
                    skipped = previous == 'b' || constant;
                } else if c == '/' && chars.peek() == Some(&'/') {
                    break;
                }
                previous = c;
            }
        }
        found
    }

    const SQL: [&str; 12] = [
        "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "PRAGMA", "ATTACH", "DETACH", "WITH",
        "DROP", "ALTER", "BEGIN",
    ];
    // Only logged by the worker, so never shown.
    const ONLY_LOGGED: [&str; 1] = ["Only packs made in CosmicZap can change"];
    let said = shipped_worker_source();
    for source in [
        include_str!("../../../../archive/src/archive/encryption.rs"),
        include_str!("../sticker_import.rs"),
        include_str!("../sticker_maker.rs"),
        include_str!("../../../../../crates/engine/src/picture_edit.rs"),
        include_str!("../sticker_store.rs"),
    ] {
        for literal in literals(source) {
            let text = literal.trim();
            let sentence = text.contains(' ')
                && (text.starts_with(|c: char| c.is_uppercase()) || text.contains("{error}"))
                && !SQL.iter().any(|word| text.starts_with(word))
                && !ONLY_LOGGED.contains(&text);
            if !sentence {
                continue;
            }
            let start = text.split("{error}").next().unwrap();
            assert!(
                said.contains(&format!("\"{start}")),
                "not said in the interface's language: {text}"
            );
        }
    }
}

#[tokio::test]
async fn downloads_use_the_chosen_folder_and_fall_back_to_the_cache() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = std::env::temp_dir().join(format!("cosmiczap-downloads-{}", std::process::id()));
    let chosen = root.join("Downloads/WhatsApp");
    worker
        .handle_command(Command::SetDownloadFolder(Some(chosen.clone())))
        .await;
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    let expected =
        download_folders::account_folder(&chosen, &worker.dirs.id, worker.me_pn.as_deref())
            .join("Alice");
    assert_eq!(worker.download_dir(chat), expected);
    assert!(
        expected.is_dir(),
        "account and chat folders are created when needed"
    );
    assert!(chosen.is_dir(), "the folder is created when needed");
    // A folder that cannot exist, such as one below a file, falls back.
    std::fs::write(root.join("file"), b"").unwrap();
    worker.download_folder = Some(root.join("file/inside"));
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    worker.download_folder = None;
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    let _ = std::fs::remove_dir_all(root);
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

/// Canonical phone and privacy ids name the same destination, including groups.
#[test]
fn download_folders_use_canonical_chat_names() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    worker.learn_lid("9", "200");
    let path = worker.download_dir(chat);
    assert_eq!(path, worker.download_dir("9@lid"));
    assert_eq!(path.file_name().unwrap(), "Alice");

    let group = "100-200@g.us";
    worker.archive.ensure_chat(group, "Family").unwrap();
    assert_eq!(worker.download_dir(group).file_name().unwrap(), "Family");

    // Another chat with the same name gets its own folder beside it.
    let namesake = "300@s.whatsapp.net";
    worker.archive.ensure_chat(namesake, "Alice").unwrap();
    assert_eq!(
        worker.download_dir(namesake).file_name().unwrap(),
        "Alice (2)"
    );
    assert_eq!(worker.download_dir(chat), path);

    // An inaccessible nested chat folder also uses the ordinary cache.
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, b"blocked").unwrap();
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
}

/// The account's folder is its phone number, whichever form of our own
/// identity WhatsApp reports, and the privacy id alone never moves it.
#[test]
fn the_account_download_folder_stays_put_across_identity_forms() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    worker.me_pn = Some("15550001111@s.whatsapp.net".into());
    worker.me_lid = None;
    let first = worker.download_dir(chat);
    assert_eq!(first, root.path().join("+15550001111").join("Alice"));
    worker.me_lid = Some("1001@lid".into());
    assert_eq!(worker.download_dir(chat), first);
    worker.me_pn = Some("15550001111:3@s.whatsapp.net".into());
    assert_eq!(worker.download_dir(chat), first);
}

/// Publication stays beside the destination, preserving names without a cache export.
#[tokio::test]
async fn organized_downloads_publish_once_without_overwriting() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    let dir = worker.download_dir(chat);
    let path = named_media_path(&dir, "application/pdf", "report.pdf").unwrap();
    std::fs::write(&path, b"existing").unwrap();
    let (temporary, file) = temporary_attachment_file(&path).unwrap();
    drop(file);
    std::fs::write(&temporary, b"download").unwrap();
    let published = publish_beside(&temporary, &path).await.unwrap();
    assert_eq!(published, dir.join("report (1).pdf"));
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    assert_eq!(std::fs::read(&published).unwrap(), b"download");
    assert!(!temporary.exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    assert!(!worker.dirs.media_cache_dir().join("report.pdf").exists());
    assert!(
        !worker
            .dirs
            .media_cache_dir()
            .join("report (1).pdf")
            .exists()
    );
}

/// Existing account/chat links must fall back without creating anything outside the root.
#[test]
fn linked_download_directories_use_the_cache() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    worker.download_folder = Some(root.path().to_owned());
    let chat = "200@s.whatsapp.net";
    worker.archive.ensure_chat(chat, "Alice").unwrap();
    let folder =
        download_folders::account_folder(root.path(), &worker.dirs.id, worker.me_pn.as_deref())
            .join("Alice");
    let account = folder.parent().unwrap();
    std::os::unix::fs::symlink(outside.path(), account).unwrap();
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    std::fs::remove_file(account).unwrap();
    std::fs::create_dir(account).unwrap();
    std::os::unix::fs::symlink(outside.path(), &folder).unwrap();
    assert_eq!(worker.download_dir(chat), worker.dirs.media_cache_dir());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

/// Selecting an already-used root must not sweep a download started in this session.
#[tokio::test]
async fn chosen_folder_cleanup_runs_once_per_account_and_root() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let root = tempfile::tempdir().unwrap();
    let dir =
        download_folders::account_folder(root.path(), &worker.dirs.id, worker.me_pn.as_deref())
            .join("Alice");
    std::fs::create_dir_all(&dir).unwrap();
    let partial = dir.join(".photo.0123456789abcdef.part");
    std::fs::write(&partial, b"old").unwrap();
    worker
        .handle_command(Command::SetDownloadFolder(Some(root.path().to_owned())))
        .await;
    assert!(
        !partial.exists(),
        "a restarted worker clears crash leftovers"
    );
    std::fs::write(&partial, b"active").unwrap();
    worker
        .handle_command(Command::SetDownloadFolder(None))
        .await;
    worker
        .handle_command(Command::SetDownloadFolder(Some(root.path().to_owned())))
        .await;
    assert_eq!(std::fs::read(&partial).unwrap(), b"active");
}

/// A local staging failure switches to a writable cache before any network transfer.
#[tokio::test]
async fn unavailable_staging_uses_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let blocked = root.path().join("blocked");
    std::fs::write(&blocked, b"not a directory").unwrap();
    let path = blocked.join("report.pdf");
    let cache = root.path().join("cache/message.pdf");
    assert!(stage_attachment(&path, None).await.is_err());
    let (actual, temporary, file) = stage_attachment(&path, Some(&cache)).await.unwrap();
    let staged = Staged(temporary.clone());
    assert_eq!(actual, cache);
    assert_eq!(temporary.parent(), cache.parent());
    drop(file);
    drop(staged);
    assert!(!temporary.exists());
    std::fs::write(root.path().join("cache-blocked"), b"blocked").unwrap();
    assert!(
        stage_attachment(&path, Some(&root.path().join("cache-blocked/file")))
            .await
            .is_err()
    );
}

/// A late publication failure preserves the verified bytes in one finished cache file.
#[tokio::test]
async fn failed_publication_uses_verified_bytes_in_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let temporary = root.path().join(".verified.0123456789abcdef.part");
    let staged = Staged(temporary.clone());
    std::fs::write(&temporary, b"verified fixture").unwrap();
    let blocked = root.path().join("blocked");
    std::fs::write(&blocked, b"keep").unwrap();
    let path = blocked.join("report.pdf");
    let cache = root.path().join("cache/message.pdf");
    assert!(
        publish_download(&temporary, &path, true, None)
            .await
            .is_err()
    );
    let saved = publish_download(&temporary, &path, true, Some(&cache))
        .await
        .unwrap();
    assert_eq!(saved, cache);
    assert_eq!(std::fs::read(&saved).unwrap(), b"verified fixture");
    assert_eq!(std::fs::read(&blocked).unwrap(), b"keep");
    drop(staged);
    assert!(!temporary.exists());
    assert_eq!(
        std::fs::read_dir(cache.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn view_once_placeholders_say_they_open_only_on_the_phone() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    for (id, unavailable, expected) in [
        (
            "once",
            wa_events::UnavailableType::ViewOnce,
            Some(Content::PhoneOnly {
                view_once: true,
                live_location: false,
                once: None,
            }),
        ),
        (
            "bot",
            wa_events::UnavailableType::Bot,
            Some(Content::PhoneOnly {
                view_once: false,
                live_location: false,
                once: None,
            }),
        ),
        ("later", wa_events::UnavailableType::Unknown, None),
    ] {
        let info = MessageInfo {
            id: id.into(),
            source: MessageSource {
                chat: "200@s.whatsapp.net".parse().unwrap(),
                sender: "200@s.whatsapp.net".parse().unwrap(),
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(100).unwrap(),
            ..Default::default()
        };
        worker.ingest_undecryptable(&info, unavailable, wa_events::DecryptFailMode::Show);
        let stored = worker
            .archive
            .message("200@s.whatsapp.net", id)
            .unwrap()
            .unwrap()
            .content;
        match expected {
            Some(content) => assert_eq!(stored, content),
            None => assert!(matches!(stored, Content::Unsupported { .. })),
        }
    }
}

/// View-once media that arrives whole, in any of its wrappers or with
/// only the inline flag, is filed as the view-once placeholder for its
/// kind, never as an attachment to download. The same wrapper around an
/// interactive message, or around plain media, changes nothing else.
#[test]
fn view_once_media_becomes_a_placeholder_for_its_kind() {
    use crate::model::OnceMedia;
    let photo = || {
        let mut proto = wa::message::ImageMessage::default();
        proto.mimetype = Some("image/jpeg".into());
        proto
    };
    let wrap = |inner: wa::Message| {
        let mut proto = wa::message::FutureProofMessage::default();
        proto.message = MessageField::some(inner);
        proto
    };
    let image = |view_once| {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = photo();
            proto.view_once = view_once;
            proto
        });
        proto
    };
    let placeholder = |kind| {
        Some(Content::PhoneOnly {
            view_once: true,
            live_location: false,
            once: Some(kind),
        })
    };
    let wrapped = [
        {
            let mut proto = wa::Message::default();
            proto.view_once_message = MessageField::some(wrap(image(None)));
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.view_once_message_v2 = MessageField::some(wrap(image(Some(true))));
            proto
        },
        {
            let mut proto = wa::Message::default();
            proto.view_once_message_v2_extension = MessageField::some(wrap(image(None)));
            proto
        },
        image(Some(true)),
    ];
    for message in &wrapped {
        assert_eq!(classify(message), placeholder(OnceMedia::Photo));
    }
    let video = {
        let mut proto = wa::Message::default();
        proto.view_once_message_v2 = MessageField::some(wrap({
            let mut proto = wa::Message::default();
            proto.video_message = MessageField::some({
                let mut proto = wa::message::VideoMessage::default();
                proto.view_once = Some(true);
                proto
            });
            proto
        }));
        proto
    };
    assert_eq!(classify(&video), placeholder(OnceMedia::Video));
    let audio = |ptt| {
        let mut proto = wa::Message::default();
        proto.view_once_message_v2 = MessageField::some(wrap({
            let mut proto = wa::Message::default();
            proto.audio_message = MessageField::some({
                let mut proto = wa::message::AudioMessage::default();
                proto.ptt = Some(ptt);
                proto.view_once = Some(true);
                proto
            });
            proto
        }));
        proto
    };
    assert_eq!(classify(&audio(true)), placeholder(OnceMedia::Voice));
    assert_eq!(classify(&audio(false)), placeholder(OnceMedia::Audio));

    assert!(matches!(
        classify(&image(None)),
        Some(Content::Image { .. })
    ));
    assert!(matches!(
        classify(&image(Some(false))),
        Some(Content::Image { .. })
    ));
    let buttons = {
        let mut proto = wa::Message::default();
        proto.view_once_message = MessageField::some(wrap({
            let mut proto = wa::Message::default();
            proto.interactive_message = MessageField::some({
                let mut proto = wa::message::InteractiveMessage::default();
                proto.body = MessageField::some({
                    let mut proto = wa::message::interactive_message::Body::default();
                    proto.text = Some("Pick one".into());
                    proto
                });
                proto
            });
            proto
        }));
        proto
    };
    assert!(
        !matches!(classify(&buttons), Some(Content::PhoneOnly { .. })),
        "interactive messages share the wrapper and stay interactive"
    );
}

#[tokio::test]
async fn outgoing_view_once_photos_preserve_wire_metadata_without_caching_the_photo() {
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        directory.path().join("session.db").to_str().unwrap(),
    )
    .await
    .unwrap();
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    let client = bot.client();
    let (mut worker, _events, _commands, _wa) = super::receipt_tests::worker();
    worker.client = Some(client.clone());
    let quote = Quoted {
        chat: None,
        id: "original".into(),
        sender: "15551234567@s.whatsapp.net".into(),
        sender_name: Some("Fixture".into()),
        summary: "Original".into(),
        labelled: Some(false),
        mentions: vec![],
    };
    let mut context = wa::ContextInfo::default();
    context.stanza_id = Some(quote.id.clone());
    context.participant = Some(quote.sender.clone());
    context.quoted_message = MessageField::some(wa::Message::text("Original"));
    for view_once in [false, true] {
        let cache = directory
            .path()
            .join(if view_once { "once" } else { "ordinary" });
        let mut prepared = Prepared {
            message: {
                let mut message = wa::Message::default();
                message.image_message = MessageField::some({
                    let mut image = wa::message::ImageMessage::default();
                    image.jpeg_thumbnail = Some(vec![1, 2, 3]);
                    image
                });
                message
            },
            content: Content::Image {
                motion: None,
                caption: None,
                media: media(Some(&"image/jpeg".to_owned()), Some(4), Some(1), Some(1)),
            },
            thumbnail: Some(vec![1, 2, 3]),
            bytes: vec![1, 2, 3, 4],
            mime: "image/jpeg".into(),
            file_name: None,
        };
        if view_once {
            mark_view_once_photo(&mut prepared).unwrap();
        }
        let (row, raw) = quoted_outbound(
            &client,
            "15551234567@s.whatsapp.net",
            "15550001111@s.whatsapp.net",
            &cache,
            prepared,
            Some("Caption".into()),
            vec!["15559876543@s.whatsapp.net".into()],
            Some((context.clone(), quote.clone())),
        )
        .await
        .unwrap();
        assert_eq!(row.quoted, Some(quote.clone()));
        if view_once {
            assert_eq!(
                row.content,
                Content::PhoneOnly {
                    view_once: true,
                    live_location: false,
                    once: Some(crate::model::OnceMedia::Photo),
                }
            );
            assert!(row.thumbnail.is_none());
            assert!(
                !cache.exists(),
                "view-once bytes must not be cached locally"
            );
        } else {
            let path = row.content.media().unwrap().path.as_ref().unwrap();
            assert_eq!(std::fs::read(path).unwrap(), [1, 2, 3, 4]);
            assert_eq!(row.thumbnail, Some(vec![1, 2, 3]));
        }
        let raw = wa::Message::decode_from_slice(&raw).unwrap();
        assert_eq!(raw.is_view_once(), view_once);
        let image = raw.image_message.as_option().unwrap();
        assert_eq!(image.view_once, view_once.then_some(true));
        assert_eq!(image.caption.as_deref(), Some("Caption"));
        let context = image.context_info.as_option().unwrap();
        assert_eq!(
            context.mentioned_jid,
            ["15559876543@s.whatsapp.net".to_owned()]
        );
        assert_eq!(context.stanza_id.as_deref(), Some("original"));
        assert_eq!(
            context.quoted_message.as_option().unwrap().text_content(),
            Some("Original")
        );
        let id = row.id.clone();
        worker.outbound(row.chat.clone(), row, raw.encode_to_vec(), None);
        let archived = wa::Message::decode_from_slice(
            &worker
                .archive
                .raw("15551234567@s.whatsapp.net", &id)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        let mut expected = raw.clone();
        if view_once {
            expected
                .image_message
                .as_option_mut()
                .unwrap()
                .jpeg_thumbnail = None;
        }
        assert_eq!(archived, expected);
        assert_eq!(
            raw.image_message.as_option().unwrap().jpeg_thumbnail,
            Some(vec![1, 2, 3]),
            "the message sent to WhatsApp must keep its thumbnail"
        );
    }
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

#[test]
fn privacy_recovery_backs_off() {
    assert_eq!(privacy_backoff(1), Duration::from_secs(30));
    assert_eq!(privacy_backoff(2), Duration::from_secs(60));
    assert_eq!(privacy_backoff(4), Duration::from_secs(240));
    assert_eq!(privacy_backoff(40), Duration::from_secs(15 * 60));
}

#[test]
fn stale_privacy_recovery_cannot_expose_a_different_linked_account() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    unconfirmed(&mut worker);
    worker.privacy_recovering = true;
    worker.privacy_generation = 1;
    worker.preferences_recovered(0, true, true);
    assert!(!worker.privacy_ready);
    assert!(worker.privacy_recovering);
    assert!(events.try_recv().is_err());
    assert!(
        worker
            .archive
            .meta("chat_privacy_ready_v1")
            .unwrap()
            .is_none()
    );
}

#[test]
fn link_previews_and_mentions_come_from_extended_text() {
    let message = {
        let mut proto = wa::Message::default();
        proto.extended_text_message = whatsapp_rust::prelude::MessageField::some({
            let mut proto = wa::message::ExtendedTextMessage::default();
            proto.text = Some("see spotifast.rocks @123456@lid".into());
            proto.matched_text = Some("https://spotifast.rocks/".into());
            proto.title = Some("spotifast.rocks".into());
            proto.description = Some("Spotify, native and fast".into());
            proto.context_info = whatsapp_rust::prelude::MessageField::some({
                let mut proto = wa::ContextInfo::default();
                proto.mentioned_jid = vec!["123456@lid".into()];
                proto
            });
            proto
        });
        proto
    };
    match classify(&message) {
        Some(Content::Text { preview, .. }) => {
            let preview = preview.expect("preview");
            assert_eq!(preview.url, "https://spotifast.rocks/");
            assert_eq!(preview.title.as_deref(), Some("spotifast.rocks"));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(mentioned_of(&message), vec!["123456@lid".to_owned()]);
}

fn composed_preview() -> crate::model::ComposedPreview {
    let mut jpeg = Vec::new();
    image::RgbImage::new(6, 4)
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg");
    crate::model::ComposedPreview {
        preview: LinkPreview {
            url: "https://ex.com/a".into(),
            title: Some("Example".into()),
            description: Some("An example page".into()),
        },
        thumbnail: Some(jpeg),
    }
}

#[test]
fn outgoing_preview_round_trips() {
    let p = composed_preview();
    let mut message = outgoing_text("look https://ex.com/a, ok".into(), None, &[]);
    attach_preview(&mut message, "https://ex.com/a", &p);
    assert_eq!(message.conversation, None);
    let extended = message.extended_text_message.as_option().expect("extended");
    assert_eq!(extended.text.as_deref(), Some("look https://ex.com/a, ok"));
    assert_eq!(extended.matched_text.as_deref(), Some("https://ex.com/a"));
    assert_eq!(extended.thumbnail_width, Some(6));
    assert_eq!(extended.thumbnail_height, Some(4));
    assert_eq!(
        classify(&message),
        Some(Content::Text {
            text: "look https://ex.com/a, ok".into(),
            preview: Some(p.preview.clone()),
        })
    );
    assert_eq!(thumbnail_of(&message), p.thumbnail);
}

#[test]
fn outgoing_preview_keeps_quote_and_mentions() {
    let mentions = vec![
        "491702222222@s.whatsapp.net".to_owned(),
        "491703333333@s.whatsapp.net".to_owned(),
    ];
    let mut quote = wa::ContextInfo::default();
    quote.stanza_id = Some("quoted".to_owned());
    let mut message = outgoing_text("hi https://ex.com/a".into(), Some(quote), &mentions);
    attach_preview(&mut message, "https://ex.com/a", &composed_preview());
    let context = context_of(&message).expect("context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
    assert_eq!(context.mentioned_jid, mentions);
}

#[tokio::test]
async fn outgoing_preview_is_attached_and_stored_only_for_the_first_link() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let text = "see https://ex.com/a, ok".to_owned();
    let (message, content, thumbnail) =
        worker.compose_text(text.clone(), None, &[], Some(composed_preview()));
    assert!(message.extended_text_message.is_set());
    assert!(matches!(
        content,
        Content::Text {
            preview: Some(_),
            ..
        }
    ));
    assert_eq!(thumbnail, composed_preview().thumbnail);
    // A text whose first link changed carries no stale card.
    let (message, content, thumbnail) = worker.compose_text(
        "see https://other.com/".into(),
        None,
        &[],
        Some(composed_preview()),
    );
    assert!(!message.extended_text_message.is_set());
    assert!(matches!(content, Content::Text { preview: None, .. }));
    assert_eq!(thumbnail, None);
    worker.link_previews_disabled = true;
    let (message, _, thumbnail) = worker.compose_text(text, None, &[], Some(composed_preview()));
    assert!(!message.extended_text_message.is_set());
    assert_eq!(thumbnail, None);
}

#[tokio::test]
async fn fetch_refused_while_disabled() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.link_previews_disabled = true;
    worker
        .handle_command(Command::FetchLinkPreview {
            url: "https://ex.com/a".into(),
        })
        .await;
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::LinkPreview { preview: None, .. }
    ));
    assert!(worker.preview_fetch.is_none());
}

#[test]
fn outgoing_mentions_share_context_with_a_quote() {
    let mentions = vec!["491702222222@s.whatsapp.net".to_owned()];
    let message = outgoing_text(
        "hello @491702222222".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("quoted".to_owned());
            proto
        }),
        &mentions,
    );

    assert_eq!(message.text_content(), Some("hello @491702222222"));
    let context = context_of(&message).expect("text context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
    assert_eq!(context.mentioned_jid, mentions);
}

#[test]
fn a_spot_goes_out_as_a_location_and_comes_back_as_one() {
    let message = outgoing_location(-23.5505, -46.6333, None);
    let location = message.location_message.as_option().expect("a location");
    assert_eq!(location.degrees_latitude, Some(-23.5505));
    assert_eq!(location.degrees_longitude, Some(-46.6333));
    assert_eq!(location.is_live, None, "a spot is not a share that moves");
    assert_eq!(location.name, None);
    assert_eq!(location.address, None);

    // The reader on the other side reads the fields we wrote, so the spot
    // arrives as the spot.
    assert_eq!(
        classify(&message),
        Some(Content::Location {
            latitude: -23.5505,
            longitude: -46.6333,
            name: None,
            address: None,
        })
    );
}

#[test]
fn a_quoted_location_carries_the_quote_inside_it() {
    let message = outgoing_location(
        -23.5505,
        -46.6333,
        Some({
            let mut context = wa::ContextInfo::default();
            context.stanza_id = Some("quoted".to_owned());
            context
        }),
    );
    let context = context_of(&message).expect("location context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
}

#[tokio::test]
async fn a_spot_sent_while_offline_goes_back_to_the_dialog() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker
        .handle_command(Command::SendLocation {
            chat: receipt_tests::PEER.into(),
            latitude: -23.5505,
            longitude: -46.6333,
            quoting: None,
        })
        .await;
    if let Event::SendRefused {
        unsent: Unsent::Location {
            latitude,
            longitude,
        },
        reason,
        ..
    } = events.try_recv().unwrap()
    {
        assert_eq!(latitude, -23.5505);
        assert_eq!(longitude, -46.6333);
        assert_eq!(reason, Refusal::Offline);
    } else {
        panic!("a refusal carries the spot back to the dialog");
    }
}

#[test]
fn mentioning_everyone_sets_its_bit_and_keeps_other_mentions() {
    let member = "491702222222@s.whatsapp.net".to_owned();
    let mentions = vec![crate::mentions::ALL_ID.to_owned(), member.clone()];
    let message = outgoing_text(
        "hello @all @491702222222".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("quoted".to_owned());
            proto.non_jid_mentions = Some(2);
            proto
        }),
        &mentions,
    );
    let context = context_of(&message).expect("text context");
    assert_eq!(context.non_jid_mentions, Some(3));
    assert_eq!(context.mentioned_jid, vec![member.clone()]);
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));

    let plain = outgoing_text(
        "hello @all".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.non_jid_mentions = Some(2);
            proto
        }),
        &[],
    );
    assert_eq!(
        context_of(&plain).and_then(|context| context.non_jid_mentions),
        Some(2),
        "the word alone does not notify"
    );

    let (worker, _, _, _) = receipt_tests::worker();
    let recorded = worker.mentions_of(&recorded_mention_ids(&message));
    assert_eq!(
        recorded,
        vec![
            MentionRef {
                user: "491702222222".into(),
                id: member,
            },
            crate::mentions::everyone_ref(),
        ]
    );
}

#[test]
fn text_edits_notify_everyone_only_when_adding_the_mention() {
    let (mut worker, _events, _inbox, _wa) = receipt_tests::worker();
    let chat = "123@g.us".to_owned();
    let member = "12025550123@s.whatsapp.net".to_owned();
    worker.archive.ensure_chat(&chat, "Group").unwrap();
    worker
        .archive
        .set_group_info(&chat, None, std::slice::from_ref(&member), false)
        .unwrap();
    for previously_mentioned in [false, true] {
        let mut original = receipt_tests::own_message("edit-target", 1);
        original.chat = chat.clone();
        // The visible word alone must not suppress a newly added mention.
        original.content = Content::text("Original @all");
        if previously_mentioned {
            original.mentions.push(crate::mentions::everyone_ref());
        }
        worker.archive.insert_message(&original, None).unwrap();
        let (message, content, mentions) = worker
            .prepare_text_edit(
                &chat,
                &original.id,
                "Edited @all @12025550123".into(),
                vec![member.clone()],
            )
            .unwrap();
        assert_eq!(message.text_content(), Some("Edited @all @12025550123"));
        let context = context_of(&message).unwrap();
        assert_eq!(
            crate::mentions::flagged(context.non_jid_mentions),
            !previously_mentioned,
            "only a newly added everyone mention should notify"
        );
        assert_eq!(context.mentioned_jid, vec![member.clone()]);
        let unsent = worker
            .archive
            .message(&chat, &original.id)
            .unwrap()
            .unwrap();
        assert_eq!(
            unsent.content, original.content,
            "nothing is stored before WhatsApp accepts the edit"
        );
        let generation = worker.begin_edit(&chat, &original.id);
        worker.edit_settled(
            chat.clone(),
            original.id.clone(),
            generation,
            Ok((content, mentions)),
        );
        let stored = worker
            .archive
            .message(&chat, &original.id)
            .unwrap()
            .unwrap();
        assert!(stored.edited);
        assert_eq!(stored.content, Content::text("Edited @all @12025550123"));
        assert_eq!(
            stored.mentions,
            worker.mentions_of(&[member.clone(), crate::mentions::ALL_ID.into()])
        );

        let (removed, content, mentions) = worker
            .prepare_text_edit(&chat, &original.id, "No mentions".into(), vec![])
            .unwrap();
        assert!(recorded_mention_ids(&removed).is_empty());
        let generation = worker.begin_edit(&chat, &original.id);
        worker.edit_settled(
            chat.clone(),
            original.id.clone(),
            generation,
            Ok((content, mentions)),
        );
        let stored = worker
            .archive
            .message(&chat, &original.id)
            .unwrap()
            .unwrap();
        assert!(stored.mentions.is_empty());
    }
}

/// A refused edit leaves the archive alone and puts the original back in
/// the bubble; a late answer to an older edit cannot replace a newer one,
/// and an edit from the phone wins over one still on its way from here.
#[test]
fn edits_reach_the_archive_only_once_whatsapp_accepts_them() {
    let (mut worker, events, _inbox, _wa) = receipt_tests::worker();
    let original = receipt_tests::own_message("edit-target", 1);
    let chat = original.chat.clone();
    let id = original.id.clone();
    worker.archive.insert_message(&original, None).unwrap();
    let stored = |worker: &Worker| worker.archive.message(&chat, &id).unwrap().unwrap();
    let text = |body: &str| (Content::text(body), Vec::new());
    let updates = |events: &std::sync::mpsc::Receiver<Event>| {
        std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                Event::MessageUpdated(message) => Some(message.content),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    let refused = worker.begin_edit(&chat, &id);
    worker.edit_settled(chat.clone(), id.clone(), refused, Err("refused".into()));
    assert_eq!(stored(&worker).content, original.content);
    assert!(!stored(&worker).edited);
    assert_eq!(
        updates(&events),
        vec![original.content.clone()],
        "the bubble gets the original back"
    );

    let older = worker.begin_edit(&chat, &id);
    let newer = worker.begin_edit(&chat, &id);
    worker.edit_settled(chat.clone(), id.clone(), older, Err("refused".into()));
    assert!(
        updates(&events).is_empty(),
        "a newer edit is still on its way"
    );
    worker.edit_settled(chat.clone(), id.clone(), newer, Ok(text("Newer")));
    let older = worker.begin_edit(&chat, &id);
    let newest = worker.begin_edit(&chat, &id);
    worker.edit_settled(chat.clone(), id.clone(), newest, Ok(text("Newest")));
    worker.edit_settled(chat.clone(), id.clone(), older, Ok(text("Late")));
    assert_eq!(stored(&worker).content, Content::text("Newest"));
    assert!(stored(&worker).edited);

    let pending = worker.begin_edit(&chat, &id);
    worker.edits.remove(&(chat.clone(), id.clone()));
    worker.edit_settled(chat.clone(), id.clone(), pending, Ok(text("Stale")));
    assert_eq!(
        stored(&worker).content,
        Content::text("Newest"),
        "the phone's edit since stays"
    );
}

#[test]
fn mention_everyone_follows_the_group_gate() {
    let (worker, _, _, _) = receipt_tests::worker();
    let chat = "123@g.us";
    worker.archive.ensure_chat(chat, "Group").unwrap();
    assert!(!worker.wants_mention_all(chat, "hi @all"));
    worker
        .archive
        .set_group_info(chat, None, &["1@s.whatsapp.net".into()], false)
        .unwrap();
    assert!(worker.wants_mention_all(chat, "hi @all"));
    assert!(!worker.wants_mention_all(chat, "hi @alligator"));
    let many: Vec<String> = (0..33)
        .map(|index| format!("{index}@s.whatsapp.net"))
        .collect();
    worker
        .archive
        .set_group_info(chat, None, &many, false)
        .unwrap();
    assert!(!worker.wants_mention_all(chat, "hi @all"));
    worker.archive.set_group_rights(chat, true, true).unwrap();
    assert!(worker.wants_mention_all(chat, "hi @all"));
}

#[test]
fn forwarding_our_own_message_carries_no_forwarded_mark() {
    let original = wa::Message::text_with_context("good morning", wa::ContextInfo::default());
    let (forward, _) = outgoing_forward(&original, None, true);
    assert!(!forward.is_forwarded());
    assert_eq!(context_of(&forward).unwrap().forwarding_score, None);
    let (forward, _) = outgoing_forward(&original, None, false);
    assert!(forward.is_forwarded());
}

/// An audio or Lottie sticker holds its reply inside a wrapper. Forwarding
/// it must not carry the message it replied to, and whose, to another
/// chat, and it takes the destination's timer.
#[test]
fn forwarding_a_wrapped_sticker_leaves_its_quote_behind() {
    for audio in [false, true] {
        let mut context = wa::ContextInfo::default();
        context.stanza_id = Some("private-id".into());
        context.participant = Some("200@s.whatsapp.net".into());
        context.remote_jid = Some("200@s.whatsapp.net".into());
        context.quoted_message = MessageField::some(wa::Message::text("private words"));
        context.expiration = Some(7_776_000);
        let mut sticker = wa::message::StickerMessage::default();
        sticker.direct_path = Some("/sticker".into());
        sticker.context_info = MessageField::some(context);
        let mut body = wa::Message::default();
        body.sticker_message = MessageField::some(sticker);
        let mut wrapper = wa::message::FutureProofMessage::default();
        wrapper.message = MessageField::some(body);
        let mut original = wa::Message::default();
        if audio {
            original.audio_sticker_message = MessageField::some(wrapper);
        } else {
            original.lottie_sticker_message = MessageField::some(wrapper);
        }

        for timer in [None, Some(86_400)] {
            let (forward, expiration) = outgoing_forward(&original, timer, false);
            assert_eq!(expiration, timer);
            assert_eq!(forward.audio_sticker_message.is_set(), audio);
            assert_eq!(forward.lottie_sticker_message.is_set(), !audio);
            let sticker = sticker_of(&forward).expect("still a sticker");
            assert_eq!(sticker.direct_path.as_deref(), Some("/sticker"));
            let context = sticker.context_info.as_option().expect("context");
            assert!(!context.quoted_message.is_set());
            assert_eq!(context.stanza_id, None);
            assert_eq!(context.participant, None);
            assert_eq!(context.remote_jid, None);
            assert_eq!(context.expiration, timer);
            assert_eq!(context.is_forwarded, Some(true));
        }
        let (own, _) = outgoing_forward(&original, None, true);
        assert!(!forwarded_of(&own));
    }
}

#[test]
fn forwarding_clears_only_the_everyone_bit() {
    let original = wa::Message::text_with_context("hello @all", {
        let mut proto = wa::ContextInfo::default();
        proto.non_jid_mentions = Some(3);
        proto
    });
    let (forward, _) = outgoing_forward(&original, None, false);
    let context = context_of(&forward).expect("forward context");
    assert_eq!(context.non_jid_mentions, Some(2));
    assert_eq!(context.is_forwarded, Some(true));
    assert!(recorded_mention_ids(&forward).is_empty());
}

/// A forward goes without the people its `@` tokens name, so nobody is
/// tagged again, and spells each token out as the name it goes by here,
/// so neither the destination nor our copy shows a bare number or
/// privacy id (#1048). The `@all` notification goes as before.
#[test]
fn forwarding_spells_out_mentions_instead_of_tagging_again() {
    let lid = "100000000001@lid".to_owned();
    let profile = "4915700000002@s.whatsapp.net".to_owned();
    let stranger = "4915700000003@s.whatsapp.net".to_owned();
    let unknown = "100000000009@lid".to_owned();
    let (mut worker, _, _, _) = receipt_tests::worker();
    let me = worker.me();
    let me_user = me.split('@').next().unwrap().to_owned();
    worker.me_name = Some("Carmine".into());
    worker
        .lid_to_pn
        .insert("100000000001".into(), "4915700000001".into());
    let contact = |id: &str, full: Option<&str>, push: Option<&str>| Contact {
        id: id.into(),
        full_name: full.map(Into::into),
        first_name: None,
        push_name: push.map(Into::into),
        saved: false,
    };
    // The contact name wins over the profile name.
    worker.contacts.insert(
        "4915700000001@s.whatsapp.net".into(),
        contact(
            "4915700000001@s.whatsapp.net",
            Some("Ada Lovelace"),
            Some("Ada"),
        ),
    );
    worker
        .contacts
        .insert(profile.clone(), contact(&profile, None, Some("Grace")));

    let text =
        format!("@100000000001 @4915700000002 @4915700000003 @100000000009 @{me_user}, see @all");
    let mut source = wa::ContextInfo::default();
    source.mentioned_jid = vec![
        lid.clone(),
        profile.clone(),
        stranger.clone(),
        unknown.clone(),
        me.clone(),
    ];
    source.non_jid_mentions = Some(1);
    let original = wa::Message::text_with_context(text.clone(), source);

    let names = worker.forward_mention_names(original.base_message());
    let spelled = format!(
        "@Ada Lovelace @Grace @{} @100000000009 @Carmine, see @all",
        crate::util::phone("4915700000003")
    );
    let (mut forward, _) = outgoing_forward(&original, None, false);
    spell_out_body(&mut forward, &names);
    assert_eq!(forward.text_content(), Some(spelled.as_str()));
    let context = context_of(&forward).expect("forward context");
    assert!(context.mentioned_jid.is_empty(), "nobody is tagged again");
    assert_eq!(context.non_jid_mentions, None, "@all does not notify");
    assert!(recorded_mention_ids(&forward).is_empty());

    let mut content = Content::text(&text);
    spell_out_content(&mut content, &names);
    assert_eq!(content, Content::text(&spelled));

    // A caption is spelled out the same way, in the message and our copy.
    let mut picture = wa::Message::default();
    picture.image_message = MessageField::some({
        let mut proto = wa::message::ImageMessage::default();
        proto.caption = Some("look @100000000001".into());
        proto
    });
    spell_out_body(&mut picture, &names);
    assert_eq!(
        picture
            .image_message
            .as_option()
            .unwrap()
            .caption
            .as_deref(),
        Some("look @Ada Lovelace")
    );
}

#[test]
fn a_reply_does_not_keep_the_quoted_everyone_bit() {
    let quoted = wa::Message::text_with_context("hello @all", {
        let mut proto = wa::ContextInfo::default();
        proto.non_jid_mentions = Some(1);
        proto
    });
    let mut context = {
        let mut proto = wa::ContextInfo::default();
        proto.non_jid_mentions = Some(3);
        proto.quoted_message = MessageField::some(quoted);
        proto
    };
    silence_everyone(&mut context);
    assert_eq!(context.non_jid_mentions, Some(2));
    let quoted = context.quoted_message.as_option().expect("quoted");
    assert_eq!(
        context_of(quoted).and_then(|inner| inner.non_jid_mentions),
        None
    );

    let wrapped = {
        let mut proto = wa::Message::default();
        proto.ephemeral_message = MessageField::some({
            let mut proto = wa::message::FutureProofMessage::default();
            proto.message = MessageField::some(wa::Message::text_with_context("wrapped @all", {
                let mut proto = wa::ContextInfo::default();
                proto.non_jid_mentions = Some(3);
                proto
            }));
            proto
        });
        proto
    };
    let mut context = {
        let mut proto = wa::ContextInfo::default();
        proto.quoted_message = MessageField::some(wrapped);
        proto
    };
    silence_everyone(&mut context);
    let quoted = context.quoted_message.as_option().unwrap();
    assert_eq!(quoted.text_content(), Some("wrapped @all"));
    assert_eq!(
        context_of(quoted.base_message()).and_then(|inner| inner.non_jid_mentions),
        Some(2)
    );
}

#[test]
fn sticker_messages_accept_quote_context() {
    let mut message = {
        let mut proto = wa::Message::default();
        proto.sticker_message = MessageField::some(wa::message::StickerMessage::default());
        proto
    };
    assert!(message.set_context_info({
        let mut proto = wa::ContextInfo::default();
        proto.stanza_id = Some("quoted".to_owned());
        proto
    }));

    let context = message
        .sticker_message
        .as_option()
        .and_then(|sticker| sticker.context_info.as_option())
        .expect("sticker context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
}

#[test]
fn missing_or_disabled_expiration_leaves_message_normal() {
    for expiration in [None, Some(0)] {
        let mut message = wa::Message::text("hello");
        assert_eq!(apply_ephemeral_expiration(&mut message, expiration), None);
        assert_eq!(message.get_ephemeral_expiration(), None);
    }
}

#[test]
fn configured_expiration_is_added_to_text() {
    for expiration in [86_400, 604_800, 7_776_000] {
        let mut message = wa::Message::text("hello");
        assert_eq!(
            apply_ephemeral_expiration(&mut message, Some(expiration)),
            Some(expiration)
        );
        assert_eq!(message.get_ephemeral_expiration(), Some(expiration));
    }
}

#[test]
fn ephemeral_reply_preserves_quote_context() {
    let mut message = outgoing_text(
        "reply".to_owned(),
        Some({
            let mut proto = wa::ContextInfo::default();
            proto.stanza_id = Some("quoted".to_owned());
            proto
        }),
        &[],
    );

    apply_ephemeral_expiration(&mut message, Some(604_800));

    let context = context_of(&message).expect("context");
    assert_eq!(context.stanza_id.as_deref(), Some("quoted"));
    assert_eq!(context.expiration, Some(604_800));
}

#[test]
fn ephemeral_media_preserves_caption() {
    let mut message = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("look".to_owned());
            proto
        });
        proto
    };

    apply_ephemeral_expiration(&mut message, Some(7_776_000));

    let image = message.image_message.as_option().expect("image");
    assert_eq!(image.caption.as_deref(), Some("look"));
    assert_eq!(
        image
            .context_info
            .as_option()
            .and_then(|info| info.expiration),
        Some(7_776_000)
    );
}

/// Audio attachments must not acquire a forwarding label from their type,
/// and forwarding metadata must not change whether a clip is a voice note.
#[test]
fn audio_type_and_forwarding_metadata_are_independent() {
    for ptt in [None, Some(false), Some(true)] {
        let voice_note = ptt.unwrap_or(false);
        let forwarded_flag = {
            let mut proto = wa::ContextInfo::default();
            proto.is_forwarded = Some(true);
            proto
        };
        let forwarding_score = {
            let mut proto = wa::ContextInfo::default();
            proto.forwarding_score = Some(1);
            proto
        };
        for (context, forwarded) in [
            (None, false),
            (Some(wa::ContextInfo::default()), false),
            (Some(forwarded_flag), true),
            (Some(forwarding_score), true),
        ] {
            let mut audio = wa::message::AudioMessage::default();
            audio.ptt = ptt;
            audio.seconds = Some(52);
            audio.context_info = context.map(MessageField::some).unwrap_or_default();
            let mut message = wa::Message::default();
            message.audio_message = MessageField::some(audio);
            assert!(
                matches!(classify(&message), Some(Content::Audio { voice_note: note, .. }) if note == voice_note)
            );
            assert_eq!(forwarded_of(message.base_message()), forwarded);
        }
    }
}

#[test]
fn forwards_use_only_the_destination_timer() {
    let context = {
        let mut proto = wa::ContextInfo::default();
        proto.expiration = Some(7_776_000);
        proto.ephemeral_setting_timestamp = Some(123);
        proto.ephemeral_shared_secret = Some(vec![1, 2, 3]);
        proto.is_forwarded = Some(true);
        proto.forwarding_score = Some(2);
        proto
    };
    let text = wa::Message::text_with_context("forward me", context.clone());
    let image = {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some({
            let mut proto = wa::message::ImageMessage::default();
            proto.caption = Some("caption".into());
            proto.direct_path = Some("/media/path".into());
            proto.context_info = MessageField::some(context.clone());
            proto
        });
        proto
    };
    let contacts = {
        let mut proto = wa::Message::default();
        proto.contacts_array_message = MessageField::some({
            let mut proto = wa::message::ContactsArrayMessage::default();
            proto.context_info = MessageField::some(context);
            proto
        });
        proto
    };
    for original in [text, image, contacts] {
        for timer in [None, Some(0), Some(86_400)] {
            let expected = timer.filter(|value| *value > 0);
            let (forward, expiration) = outgoing_forward(&original, timer, false);
            assert_eq!(expiration, expected);
            assert_eq!(forward.get_ephemeral_expiration(), expected);
            let context = context_of(&forward).unwrap();
            assert_eq!(context.expiration, expected);
            assert_eq!(context.ephemeral_setting_timestamp, None);
            assert_eq!(context.ephemeral_shared_secret, None);
            assert_eq!(context.is_forwarded, Some(true));
            assert_eq!(context.forwarding_score, Some(3));
            if let Some(image) = forward.image_message.as_option() {
                assert_eq!(image.caption.as_deref(), Some("caption"));
                assert_eq!(image.direct_path.as_deref(), Some("/media/path"));
            }
            assert_eq!(original.get_ephemeral_expiration(), Some(7_776_000));
        }
    }
}

/// Checks that forwarding retains content while removing source conversation delivery and quote state.
#[test]
fn forwarded_rows_keep_content_but_reset_conversation_state() {
    let source = Message {
        id: "source".into(),
        chat: "one@s.whatsapp.net".into(),
        sender: "one@s.whatsapp.net".into(),
        sender_name: Some("Ada".into()),
        from_me: false,
        timestamp: 10,
        content: Content::text("hello"),
        status: Delivery::Read,
        delivered_at: Some(11),
        read_at: Some(12),
        quoted: Some(Quoted {
            labelled: None,
            chat: None,
            id: "quoted".into(),
            sender: "two@s.whatsapp.net".into(),
            sender_name: Some("Bob".into()),
            summary: "earlier".into(),
            mentions: Vec::new(),
        }),
        reactions: vec![Reaction {
            sender: "two@s.whatsapp.net".into(),
            from_me: false,
            emoji: "👍".into(),
        }],
        history_order: None,
        edited: true,
        mentions: Vec::new(),
        forwarded: false,
        thumbnail: Some(vec![1]),
    };
    let mention = MentionRef {
        user: "3".into(),
        id: "3@s.whatsapp.net".into(),
    };

    let forwarded = forwarded_row(
        source,
        "target@g.us".into(),
        "me@s.whatsapp.net".into(),
        "new".into(),
        20,
        vec![mention.clone()],
        Some(vec![2]),
    );

    assert_eq!(forwarded.id, "new");
    assert_eq!(forwarded.chat, "target@g.us");
    assert_eq!(forwarded.sender, "me@s.whatsapp.net");
    assert!(forwarded.from_me && forwarded.forwarded);
    assert_eq!(forwarded.timestamp, 20);
    assert_eq!(forwarded.status, Delivery::Pending);
    assert!(forwarded.delivered_at.is_none() && forwarded.read_at.is_none());
    assert!(forwarded.quoted.is_none() && forwarded.reactions.is_empty());
    assert!(!forwarded.edited);
    assert_eq!(forwarded.mentions, vec![mention]);
    assert_eq!(forwarded.thumbnail, Some(vec![2]));
    assert_eq!(forwarded.content, Content::text("hello"));
}

#[test]
fn a_jpeg_photo_keeps_its_bytes_and_an_opaque_one_becomes_a_jpeg() {
    let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        2600,
        24,
        image::Rgba([200, 30, 30, 255]),
    ));
    let jpeg = encode_jpeg(&image, 80).unwrap();
    let photo = InlinePhoto::from_file(jpeg.clone()).unwrap();
    assert_eq!(photo.bytes, jpeg);
    assert_eq!(photo.mime, "image/jpeg");
    for format in [image::ImageFormat::Png, image::ImageFormat::WebP] {
        let mut file = Vec::new();
        image
            .write_to(&mut io::Cursor::new(&mut file), format)
            .unwrap();
        let photo = InlinePhoto::from_file(file).unwrap();
        assert_eq!(photo.mime, "image/jpeg", "{format:?}");
        assert_eq!(&photo.bytes[..2], &[0xff, 0xd8]);
        assert_eq!((photo.width, photo.height), (2600, 24));
        let thumbnail = photo.thumbnail.unwrap();
        let small =
            image::load_from_memory_with_format(&thumbnail, image::ImageFormat::Jpeg).unwrap();
        assert!(small.width() <= THUMBNAIL_SIDE && small.height() <= THUMBNAIL_SIDE);
    }
}

/// Pasted, PNG and WebP pictures alike (#792, #1510).
#[test]
fn a_photo_with_a_see_through_pixel_keeps_its_transparency() {
    let pixels = image::RgbaImage::from_fn(16, 16, |x, y| {
        image::Rgba([x as u8, y as u8, 100, if x == 3 { 128 } else { 255 }])
    });
    let image = image::DynamicImage::ImageRgba8(pixels.clone());
    let mut photos = vec![InlinePhoto::from_pixels(&image).unwrap()];
    for format in [image::ImageFormat::Png, image::ImageFormat::WebP] {
        let mut file = Vec::new();
        image
            .write_to(&mut io::Cursor::new(&mut file), format)
            .unwrap();
        photos.push(InlinePhoto::from_file(file).unwrap());
    }
    for photo in photos {
        assert_eq!(photo.mime, "image/png");
        assert_eq!((photo.width, photo.height), (16, 16));
        let sent =
            image::load_from_memory_with_format(&photo.bytes, image::ImageFormat::Png).unwrap();
        assert_eq!(sent.into_rgba8(), pixels);
    }
}

/// A PNG can carry a place, an author or a comment beside its pixels.
/// None of it goes out with the photo.
#[test]
fn a_transparent_photo_leaves_its_files_metadata_behind() {
    let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 128]));
    let mut file = Vec::new();
    {
        use image::ImageEncoder;
        let mut encoder = image::codecs::png::PngEncoder::new(&mut file);
        encoder
            .set_exif_metadata(b"synthetic place".to_vec())
            .unwrap();
        encoder
            .set_icc_profile(b"synthetic profile".to_vec())
            .unwrap();
        encoder
            .write_image(pixels.as_raw(), 8, 8, image::ExtendedColorType::Rgba8)
            .unwrap();
    }
    let chunks = |png: &[u8]| {
        let mut names = Vec::new();
        let mut at = 8;
        while let Some(head) = png.get(at..at + 8) {
            names.push(String::from_utf8_lossy(&head[4..]).into_owned());
            at += 12 + u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        }
        names
    };
    let before = chunks(&file);
    assert!(before.contains(&"eXIf".to_owned()) && before.contains(&"iCCP".to_owned()));
    let photo = InlinePhoto::from_file(file).unwrap();
    assert!(
        chunks(&photo.bytes)
            .iter()
            .all(|name| ["IHDR", "IDAT", "IEND"].contains(&name.as_str())),
        "{:?}",
        chunks(&photo.bytes)
    );
}

#[test]
fn millisecond_timestamps_are_normalised() {
    assert_eq!(seconds(1_700_000_000), 1_700_000_000);
    assert_eq!(seconds(1_700_000_000_000), 1_700_000_000);
    assert_eq!(seconds(-1), 0);
}
