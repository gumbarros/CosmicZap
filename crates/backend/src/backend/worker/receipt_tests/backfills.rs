//! Rows an older build filed, brought up to date.

use super::*;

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
