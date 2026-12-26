//! Photos, videos and audio as they are sent.

use super::*;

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
async fn outgoing_view_once_photos_preserve_wire_metadata_without_caching_the_photo() {
    let directory = tempfile::tempdir().unwrap();
    let store = whatsapp_rust::store::SqliteStore::open(
        directory.path().join("session.db").to_str().unwrap(),
    )
    .await
    .unwrap();
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    let client = bot.client();
    let (mut worker, _events, _commands, _wa) = super::super::receipt_tests::worker();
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
