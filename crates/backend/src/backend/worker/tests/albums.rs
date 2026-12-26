//! Albums and their members.

use super::*;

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

/// A failed derived-row write keeps the album backfill retryable and preserves local paths.
#[test]
fn failed_album_backfill_retries_without_losing_downloaded_media() {
    let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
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
