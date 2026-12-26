//! Reading a message into what the chat shows.

use super::*;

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

#[test]
fn millisecond_timestamps_are_normalised() {
    assert_eq!(seconds(1_700_000_000), 1_700_000_000);
    assert_eq!(seconds(1_700_000_000_000), 1_700_000_000);
    assert_eq!(seconds(-1), 0);
}
