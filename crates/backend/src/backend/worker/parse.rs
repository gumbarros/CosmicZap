//! Reads message protobufs into the application's content types.

use super::*;

/// Stable sticker hash across messages and the phone's recent list.
pub(super) fn sticker_hash(sha256: Option<&[u8]>, enc_sha256: Option<&[u8]>) -> Option<String> {
    let bytes = sha256
        .filter(|bytes| !bytes.is_empty())
        .or(enc_sha256.filter(|bytes| !bytes.is_empty()))?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The message an edit, a deletion or a reaction names.
pub(super) fn message_target(message: &wa::Message) -> Option<String> {
    match message.protocol_message.as_option() {
        Some(protocol) => protocol.key.as_option().and_then(|key| key.id.clone()),
        None => reaction_target(message),
    }
}

/// The message a reaction names, plain or encrypted.
pub(super) fn reaction_target(message: &wa::Message) -> Option<String> {
    if let Some(reaction) = message.reaction_message.as_option() {
        return reaction.key.as_option().and_then(|key| key.id.clone());
    }
    if !message.enc_reaction_message.is_set() {
        return None;
    }
    extract_secret_encrypted(message)
        .filter(|env| env.kind == SecretEncKind::EncReaction)
        .and_then(|env| env.target_id().map(str::to_owned))
}

/// The broadcast list a contact's message came through, when it is one: the
/// list it was addressed to, which its receipts go back to.
pub(super) fn received_through_list(source: &MessageSource) -> Option<String> {
    (source.chat.is_broadcast_list() && !source.is_from_me).then(|| source.chat.to_non_ad_string())
}

/// Converts optional protocol dimensions and file size into local attachment metadata.
pub(super) fn media(
    mime: Option<&String>,
    size: Option<u64>,
    width: Option<u32>,
    height: Option<u32>,
) -> Media {
    Media {
        mime: mime.cloned().unwrap_or_default(),
        size: size.unwrap_or(0),
        width,
        height,
        album: None,
        path: None,
        state: Default::default(),
    }
}

pub(super) fn document_attachment(
    document: &wa::message::DocumentMessage,
) -> crate::model::InteractiveDocument {
    crate::model::InteractiveDocument {
        media: media(document.mimetype.as_ref(), document.file_length, None, None),
        file_name: non_empty(&document.file_name)
            .or_else(|| non_empty(&document.title))
            .map_or_else(
                || Content::UNNAMED_DOCUMENT.to_owned(),
                |name| crate::safety::plain_file_name(&name),
            ),
        // Archives and other files without pages arrive with a count of 0.
        pages: document.page_count.filter(|&pages| pages > 0),
    }
}

pub(super) fn non_empty(text: &Option<String>) -> Option<String> {
    text.clone().filter(|text| !text.trim().is_empty())
}

/// Extracts quote and mention context from a message.
pub(super) fn context_of(base: &wa::Message) -> Option<&wa::ContextInfo> {
    if let Some(inner) = bot_replies::invoked(base) {
        return context_of(inner);
    }
    if let Some(reply) = base.rich_response_message.as_option() {
        return reply.context_info.as_option();
    }
    if let Some(text) = base.extended_text_message.as_option() {
        return text.context_info.as_option();
    }
    if let Some(image) = base.image_message.as_option() {
        return image.context_info.as_option();
    }
    if let Some(video) = base
        .video_message
        .as_option()
        .or(base.ptv_message.as_option())
    {
        return video.context_info.as_option();
    }
    if let Some(audio) = base.audio_message.as_option() {
        return audio.context_info.as_option();
    }
    if let Some(document) = base.document_message.as_option() {
        return document.context_info.as_option();
    }
    if let Some(sticker) = sticker_of(base) {
        return sticker.context_info.as_option();
    }
    if let Some(location) = base.location_message.as_option() {
        return location.context_info.as_option();
    }
    if let Some(location) = base.live_location_message.as_option() {
        return location.context_info.as_option();
    }
    if let Some(invite) = base.group_invite_message.as_option() {
        return invite.context_info.as_option();
    }
    if let Some(contact) = base.contact_message.as_option() {
        return contact.context_info.as_option();
    }
    if let Some(contacts) = base.contacts_array_message.as_option() {
        return contacts.context_info.as_option();
    }
    if let Some(poll) = polls::definition(base) {
        return poll.context_info.as_option();
    }
    interactive::context(base)
}

/// Returns raw JIDs mentioned by a message.
pub(super) fn mentioned_of(base: &wa::Message) -> Vec<String> {
    context_of(base)
        .map(|context| context.mentioned_jid.clone())
        .unwrap_or_default()
}

/// Participant JIDs plus [`crate::mentions::ALL_ID`] when everyone was notified.
pub(super) fn recorded_mention_ids(base: &wa::Message) -> Vec<String> {
    let mut ids = mentioned_of(base);
    if crate::mentions::flagged(context_of(base).and_then(|context| context.non_jid_mentions)) {
        crate::mentions::push_everyone_id(&mut ids);
    }
    ids
}

/// Whether WhatsApp shows this message as forwarded many times. whatsapp-rust
/// raises the score of a forward to its frequently-forwarded sentinel (127)
/// once it reaches 5, the threshold WhatsApp Web uses.
pub(super) fn frequently_forwarded(base: &wa::Message) -> bool {
    const FREQUENTLY_FORWARDED_SCORE: u32 = 5;
    context_of(base)
        .and_then(|context| context.forwarding_score)
        .is_some_and(|score| score >= FREQUENTLY_FORWARDED_SCORE)
}

pub(super) fn forwarded_of(base: &wa::Message) -> bool {
    context_of(base).is_some_and(|context| {
        context.is_forwarded.unwrap_or(false) || context.forwarding_score.unwrap_or(0) > 0
    })
}

/// Extracts the attachment or link-preview thumbnail.
pub(super) fn thumbnail_of(base: &wa::Message) -> Option<Vec<u8>> {
    let bytes = if let Some(image) = base.image_message.as_option() {
        image.jpeg_thumbnail.clone()
    } else if let Some(video) = base
        .video_message
        .as_option()
        .or(base.ptv_message.as_option())
    {
        video.jpeg_thumbnail.clone()
    } else if let Some(document) = base.document_message.as_option() {
        document.jpeg_thumbnail.clone()
    } else if let Some(location) = base.location_message.as_option() {
        location.jpeg_thumbnail.clone()
    } else if let Some(live) = base.live_location_message.as_option() {
        live.jpeg_thumbnail.clone()
    } else if let Some(invite) = base.group_invite_message.as_option() {
        invite.jpeg_thumbnail.clone()
    } else if let Some(text) = base.extended_text_message.as_option() {
        text.jpeg_thumbnail.clone()
    } else {
        interactive::image(base)
            .and_then(|image| image.jpeg_thumbnail.clone())
            .or_else(|| {
                interactive::document(base).and_then(|document| document.jpeg_thumbnail.clone())
            })
    };
    bytes.filter(|bytes| !bytes.is_empty())
}

/// Lottie and audio stickers keep their media in FutureProofMessage ->
/// Message -> StickerMessage. Use the same extraction for both
/// classification and downloads.
pub(super) fn sticker_of(base: &wa::Message) -> Option<&wa::message::StickerMessage> {
    base.sticker_message.as_option().or_else(|| {
        [&base.lottie_sticker_message, &base.audio_sticker_message]
            .into_iter()
            .find_map(|wrapper| {
                wrapper
                    .as_option()?
                    .message
                    .as_option()?
                    .sticker_message
                    .as_option()
            })
    })
}

/// The sound an audio sticker carries.
pub(super) fn sticker_audio_of(base: &wa::Message) -> Option<&wa::message::AudioMessage> {
    match sticker_of(base)?.audio.as_ref()? {
        wa::message::sticker_message::Audio::AudioMessage(audio) => Some(audio),
        _ => None,
    }
}

/// Converts a protocol message to visible content, or `None` for internal
/// traffic. Takes the whole message, wrappers included: view-once media
/// arrives wrapped, and WhatsApp keeps it for the phone, so a linked device
/// shows a placeholder instead of an attachment that cannot be fetched.
/// The message inside the wrappers that only carry another copy of it: the
/// device-sent copy, then the disappearing, view-once, document-with-caption
/// and edit wrappers, peeled once each in that order. whatsapp-rust's
/// `get_base_message` peels every future-proof wrapper since its #2076,
/// among them the associated child that makes a message a motion photo's clip
/// or an HD copy, a group status mention, and a bot invocation, all of which
/// are read from the message holding the wrapper here.
pub(crate) trait BaseMessage {
    fn base_message(&self) -> &wa::Message;
}

pub(super) fn classify(message: &wa::Message) -> Option<Content> {
    let content = classify_base(message.base_message())?;
    // Interactive messages travel in the same wrapper, so only media turns
    // into a placeholder.
    if message.is_view_once()
        && let Some(kind) = crate::model::OnceMedia::of(&content)
    {
        return Some(Content::PhoneOnly {
            view_once: true,
            live_location: false,
            once: Some(kind),
        });
    }
    Some(content)
}

/// [`classify`] for a message with its wrappers already removed.
pub(super) fn classify_base(base: &wa::Message) -> Option<Content> {
    if let Some(inner) = bot_replies::invoked(base) {
        return classify_base(inner);
    }
    if let Some(text) = base.text_content() {
        let preview = base.extended_text_message.as_option().and_then(|extended| {
            let title = non_empty(&extended.title);
            let description = non_empty(&extended.description);
            let has_picture = extended
                .jpeg_thumbnail
                .as_ref()
                .is_some_and(|bytes| !bytes.is_empty());
            if title.is_none() && description.is_none() && !has_picture {
                return None;
            }
            let url = non_empty(&extended.matched_text)
                .and_then(|url| crate::safety::preview_url(&url))
                .or_else(|| {
                    crate::safety::first_link(text).and_then(|url| crate::safety::preview_url(&url))
                })?;
            Some(LinkPreview {
                url,
                title,
                description,
            })
        });
        return Some(Content::Text {
            text: text.to_owned(),
            preview,
        });
    }
    if let Some(image) = base.image_message.as_option() {
        let parent = image
            .context_info
            .as_option()
            .and_then(|context| context.paired_media_type)
            == Some(wa::context_info::PairedMediaType::MOTION_PHOTO_PARENT);
        return Some(Content::Image {
            motion: parent.then(Default::default),
            caption: non_empty(&image.caption),
            media: album_media(
                base,
                media(
                    image.mimetype.as_ref(),
                    image.file_length,
                    image.width,
                    image.height,
                ),
            ),
        });
    }
    if let Some(video) = base
        .video_message
        .as_option()
        .or(base.ptv_message.as_option())
    {
        return Some(Content::Video {
            caption: non_empty(&video.caption),
            media: album_media(
                base,
                media(
                    video.mimetype.as_ref(),
                    video.file_length,
                    video.width,
                    video.height,
                ),
            ),
            seconds: video.seconds,
            gif: video.gif_playback.unwrap_or(false),
            note: base.video_message.as_option().is_none(),
        });
    }
    if let Some(audio) = base.audio_message.as_option() {
        return Some(Content::Audio {
            media: media(audio.mimetype.as_ref(), audio.file_length, None, None),
            seconds: audio.seconds,
            voice_note: audio.ptt.unwrap_or(false),
            waveform: audio.waveform.clone().unwrap_or_default(),
        });
    }
    if let Some(document) = base.document_message.as_option() {
        let caption = non_empty(&document.caption);
        let document = document_attachment(document);
        return Some(Content::Document {
            media: document.media,
            file_name: document.file_name,
            caption,
            pages: document.pages,
        });
    }
    if let Some(sticker) = sticker_of(base) {
        let lottie = base.lottie_sticker_message.is_set()
            || sticker.is_lottie.unwrap_or(false)
            || sticker.mimetype.as_deref() == Some("application/was");
        let mut attachment = media(
            sticker.mimetype.as_ref(),
            sticker.file_length,
            sticker.width,
            sticker.height,
        );
        if lottie {
            attachment.mime = "application/was".to_owned();
        }
        return Some(Content::Sticker {
            media: attachment,
            animated: lottie || sticker.is_animated.unwrap_or(false),
            audio: sticker_audio_of(base).map(|_| Default::default()),
        });
    }
    if let Some(location) = base.location_message.as_option() {
        if location.is_live == Some(true) {
            return live_location_of(base).map(|(content, _)| content);
        }
        return Some(Content::Location {
            latitude: location.degrees_latitude.unwrap_or(0.0),
            longitude: location.degrees_longitude.unwrap_or(0.0),
            name: non_empty(&location.name),
            address: non_empty(&location.address),
        });
    }
    if base.live_location_message.is_set() {
        return live_location_of(base).map(|(content, _)| content);
    }
    if let Some(contact) = base.contact_message.as_option() {
        return Some(Content::Contact {
            display_name: non_empty(&contact.display_name).unwrap_or_else(|| "Contact".to_owned()),
            vcard: contact.vcard.clone().unwrap_or_default(),
        });
    }
    if let Some(contacts) = base.contacts_array_message.as_option() {
        let count = contacts.contacts.len();
        return Some(Content::Contact {
            display_name: non_empty(&contacts.display_name)
                .unwrap_or_else(|| format!("{count} contacts")),
            vcard: contacts
                .contacts
                .iter()
                .filter_map(|contact| contact.vcard.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        });
    }
    if let Some(poll) = polls::definition(base) {
        return Some(Content::Poll {
            question: non_empty(&poll.name).unwrap_or_else(|| "Poll".to_owned()),
            state: crate::model::PollState {
                selectable: poll.selectable_options_count.unwrap_or(0) as usize,
                hide_voter_names: poll.hide_participant_name.unwrap_or(false),
                ..Default::default()
            },
            options: poll
                .options
                .iter()
                .map(|option| option.option_name.clone().unwrap_or_default())
                .collect(),
        });
    }
    if base.placeholder_message.is_set() {
        // The phone masks some messages from linked devices, live locations
        // among them, and sends this stand-in so the chat still shows them.
        return Some(Content::PhoneOnly {
            view_once: false,
            live_location: false,
            once: None,
        });
    }
    if let Some(reply) = base.rich_response_message.as_option() {
        return Some(bot_replies::content(reply));
    }
    let unsupported = |what: &str| {
        Some(Content::Unsupported {
            what: what.to_owned(),
        })
    };
    if base.album_message.is_set()
        || motion_photo_child(base)
        || hd_copy(base)
        || group_status_mention(base)
    {
        return None;
    }
    if let Some(invite) = base.group_invite_message.as_option() {
        return Some(group_invites::content(invite));
    }
    if base.event_message.is_set() {
        return unsupported("event");
    }
    if let Some(pack) = base.sticker_pack_message.as_option() {
        return Some(stickers::sticker_pack_content(pack));
    }
    if let Some(content) = interactive::classify(base) {
        return Some(content);
    }
    if base.product_message.is_set() || base.order_message.is_set() {
        return unsupported("product");
    }
    if base.send_payment_message.is_set()
        || base.request_payment_message.is_set()
        || base.payment_invite_message.is_set()
        || base.invoice_message.is_set()
    {
        return unsupported("payment");
    }
    if let Some(log) = base.call_log_messsage.as_option() {
        return Some(calls::call_log_content(log));
    }
    if base.scheduled_call_creation_message.is_set() {
        return unsupported("call");
    }
    if base.poll_update_message.is_set()
        || base.enc_reaction_message.is_set()
        || base.enc_comment_message.is_set()
        || base.enc_event_response_message.is_set()
        || base.keep_in_chat_message.is_set()
        || base.pin_in_chat_message.is_set()
        || base.sender_key_distribution_message.is_set()
        || base
            .fast_ratchet_key_sender_key_distribution_message
            .is_set()
        || base.sticker_sync_rmr_message.is_set()
        || base.device_sent_message.is_set()
        || base.secret_encrypted_message.is_set()
        || base.message_history_bundle.is_set()
        || base.message_history_notice.is_set()
        || base.bot_invoke_message.is_set()
        || base.group_root_key_share.is_set()
        || base.root_secret_distribute_message.is_set()
        || base.poll_add_option_message.is_set()
        || base.bot_task_message.is_set()
        || base.status_notification_message.is_set()
    {
        return None;
    }
    // Most messages carry `message_context_info` (secrets, bot metadata), so
    // it marks nothing on its own: content beside it that is not recognised
    // above is shown as unsupported rather than dropped.
    let without_metadata = {
        let mut proto = base.clone();
        proto.message_context_info = MessageField::none();
        proto
    };
    if without_metadata == wa::Message::default() {
        return None;
    }
    unsupported("message")
}

/// Whether `base` carries the video half of a motion photo. The photo is a
/// message of its own, so the clip beside it is not a second message.
pub(super) fn motion_photo_child(base: &wa::Message) -> bool {
    use wa::context_info::PairedMediaType;
    use wa::message_association::AssociationType;
    let Some(child) = base
        .associated_child_message
        .as_option()
        .and_then(|wrapper| wrapper.message.as_option())
    else {
        return false;
    };
    let associated = |message: &wa::Message| {
        message
            .message_context_info
            .as_option()
            .and_then(|context| context.message_association.as_option())
            .and_then(|association| association.association_type)
            == Some(AssociationType::MOTION_PHOTO)
    };
    associated(base)
        || associated(child)
        || child
            .video_message
            .as_option()
            .and_then(|video| video.context_info.as_option())
            .and_then(|context| context.paired_media_type)
            == Some(PairedMediaType::MOTION_PHOTO_CHILD)
}

/// Whether `base` is the notice that someone mentioned this group in their
/// status. The phone and WhatsApp for Mac show no message for it in the
/// group, and its status is not something a linked device can open (#595).
pub(super) fn group_status_mention(base: &wa::Message) -> bool {
    base.group_status_mention_message.is_set()
}

/// Whether `base` carries the HD copy of a photo or video that was also sent
/// in standard quality. The standard copy is the message, so the HD copy
/// beside it is not a second one.
pub(super) fn hd_copy(base: &wa::Message) -> bool {
    use wa::context_info::PairedMediaType;
    use wa::message_association::AssociationType;
    let Some(child) = base
        .associated_child_message
        .as_option()
        .and_then(|wrapper| wrapper.message.as_option())
    else {
        return false;
    };
    let dual_upload = |message: &wa::Message| {
        matches!(
            message
                .message_context_info
                .as_option()
                .and_then(|context| context.message_association.as_option())
                .and_then(|association| association.association_type),
            Some(
                AssociationType::HD_IMAGE_DUAL_UPLOAD
                    | AssociationType::HD_VIDEO_DUAL_UPLOAD
                    | AssociationType::HEVC_VIDEO_DUAL_UPLOAD
            )
        )
    };
    let paired = child
        .image_message
        .as_option()
        .and_then(|image| image.context_info.as_option())
        .or_else(|| {
            child
                .video_message
                .as_option()
                .and_then(|video| video.context_info.as_option())
        })
        .and_then(|context| context.paired_media_type);
    dual_upload(base)
        || dual_upload(child)
        || matches!(
            paired,
            Some(
                PairedMediaType::HD_IMAGE_CHILD
                    | PairedMediaType::HD_VIDEO_CHILD
                    | PairedMediaType::HEVC_VIDEO_CHILD
            )
        )
}

/// The id of the photo a motion photo's clip belongs to, and the clip as a
/// bare video message: what a later download needs and nothing else.
pub(super) fn motion_clip(base: &wa::Message) -> Option<(String, Vec<u8>)> {
    if !motion_photo_child(base) {
        return None;
    }
    let child = base
        .associated_child_message
        .as_option()?
        .message
        .as_option()?;
    let video = child.video_message.as_option()?;
    let parent = [base, child].into_iter().find_map(|message| {
        message
            .message_context_info
            .as_option()?
            .message_association
            .as_option()?
            .parent_message_key
            .as_option()?
            .id
            .clone()
            .filter(|id| !id.is_empty())
    })?;
    let clip = {
        let mut proto = wa::Message::default();
        proto.video_message = MessageField::some(video.clone());
        proto
    };
    Some((parent, clip.encode_to_vec()))
}

/// Builds synthetic album attachments with explicit protocol parent ids.
pub(super) fn album_media(base: &wa::Message, mut media: Media) -> Media {
    media.album = base
        .message_context_info
        .as_option()
        .and_then(|context| context.message_association.as_option())
        .filter(|association| {
            association.association_type
                == Some(wa::message_association::AssociationType::MEDIA_ALBUM)
        })
        .and_then(|association| association.parent_message_key.as_option())
        .and_then(|key| key.id.clone());
    media
}

/// The message a pin names, whether it pins or unpins it, and for how long.
pub(super) fn pin_action(
    pin: &wa::message::PinInChatMessage,
    duration: u32,
) -> Option<(String, bool, u32)> {
    let id = pin
        .key
        .as_option()
        .and_then(|key| key.id.clone())
        .filter(|id| !id.is_empty())?;
    let pinned = !matches!(
        pin.r#type,
        Some(wa::message::pin_in_chat_message::Type::UnpinForAll)
    );
    Some((id, pinned, duration))
}

/// Displayed emoji for a reaction: `text`, else `groupingKey` when text is empty.
pub(super) fn reaction_emoji(text: Option<&str>, grouping_key: Option<&str>) -> Option<String> {
    [text, grouping_key]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|emoji| !emoji.is_empty())
        .map(str::to_owned)
}

pub(super) fn message_secret_from_raw(raw: &[u8]) -> Option<Vec<u8>> {
    let message = wa::Message::decode_from_slice(raw).ok()?;
    let base = message.base_message();
    message
        .message_context_info
        .as_option()
        .or(base.message_context_info.as_option())
        .and_then(|context| context.message_secret.clone())
        .filter(|secret| secret.len() == 32)
}

pub(super) fn ensure_message_secret(raw: Vec<u8>, secret: Option<&[u8]>) -> Vec<u8> {
    let Some(secret) = secret.filter(|secret| secret.len() == 32) else {
        return raw;
    };
    if message_secret_from_raw(&raw).is_some() {
        return raw;
    }
    let Ok(mut message) = wa::Message::decode_from_slice(&raw) else {
        return raw;
    };
    let mut context = message
        .message_context_info
        .into_option()
        .unwrap_or_default();
    context.message_secret = Some(secret.to_vec());
    message.message_context_info = MessageField::some(context);
    message.encode_to_vec()
}
