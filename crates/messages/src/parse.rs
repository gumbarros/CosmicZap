//! Reads message protobufs into the application's content types.

use super::*;

/// Stable sticker hash across messages and the phone's recent list.
pub fn sticker_hash(sha256: Option<&[u8]>, enc_sha256: Option<&[u8]>) -> Option<String> {
    let bytes = sha256
        .filter(|bytes| !bytes.is_empty())
        .or(enc_sha256.filter(|bytes| !bytes.is_empty()))?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The message an edit, a deletion or a reaction names.
pub fn message_target(message: &wa::Message) -> Option<String> {
    match message.protocol_message.as_option() {
        Some(protocol) => protocol.key.as_option().and_then(|key| key.id.clone()),
        None => reaction_target(message),
    }
}

/// The message a reaction names, plain or encrypted.
pub fn reaction_target(message: &wa::Message) -> Option<String> {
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
pub fn received_through_list(source: &MessageSource) -> Option<String> {
    (source.chat.is_broadcast_list() && !source.is_from_me).then(|| source.chat.to_non_ad_string())
}

/// Converts optional protocol dimensions and file size into local attachment metadata.
pub fn media(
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

pub fn document_attachment(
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

pub(crate) fn non_empty(text: &Option<String>) -> Option<String> {
    text.clone().filter(|text| !text.trim().is_empty())
}

/// Extracts quote and mention context from a message.
pub fn context_of(base: &wa::Message) -> Option<&wa::ContextInfo> {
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
pub fn mentioned_of(base: &wa::Message) -> Vec<String> {
    context_of(base)
        .map(|context| context.mentioned_jid.clone())
        .unwrap_or_default()
}

/// Participant JIDs plus [`crate::mentions::ALL_ID`] when everyone was notified.
pub fn recorded_mention_ids(base: &wa::Message) -> Vec<String> {
    let mut ids = mentioned_of(base);
    if crate::mentions::flagged(context_of(base).and_then(|context| context.non_jid_mentions)) {
        crate::mentions::push_everyone_id(&mut ids);
    }
    ids
}

/// Whether WhatsApp shows this message as forwarded many times. whatsapp-rust
/// raises the score of a forward to its frequently-forwarded sentinel (127)
/// once it reaches 5, the threshold WhatsApp Web uses.
pub fn frequently_forwarded(base: &wa::Message) -> bool {
    const FREQUENTLY_FORWARDED_SCORE: u32 = 5;
    context_of(base)
        .and_then(|context| context.forwarding_score)
        .is_some_and(|score| score >= FREQUENTLY_FORWARDED_SCORE)
}

pub fn forwarded_of(base: &wa::Message) -> bool {
    context_of(base).is_some_and(|context| {
        context.is_forwarded.unwrap_or(false) || context.forwarding_score.unwrap_or(0) > 0
    })
}

/// Extracts the attachment or link-preview thumbnail.
pub fn thumbnail_of(base: &wa::Message) -> Option<Vec<u8>> {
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
pub fn sticker_of(base: &wa::Message) -> Option<&wa::message::StickerMessage> {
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
pub fn sticker_audio_of(base: &wa::Message) -> Option<&wa::message::AudioMessage> {
    match sticker_of(base)?.audio.as_ref()? {
        wa::message::sticker_message::Audio::AudioMessage(audio) => Some(audio),
        _ => None,
    }
}

/// The message inside the wrappers that only carry another copy of it: the
/// device-sent copy, then the disappearing, view-once, document-with-caption
/// and edit wrappers, peeled once each in that order. whatsapp-rust's
/// `get_base_message` peels every future-proof wrapper since its #2076,
/// among them the associated child that makes a message a motion photo's clip
/// or an HD copy, a group status mention, and a bot invocation, all of which
/// are read from the message holding the wrapper here.
pub trait BaseMessage {
    fn base_message(&self) -> &wa::Message;
}

impl BaseMessage for wa::Message {
    fn base_message(&self) -> &wa::Message {
        let mut current = self;
        macro_rules! peel {
            ($field:ident) => {
                if let Some(inner) = current
                    .$field
                    .as_option()
                    .and_then(|wrapper| wrapper.message.as_option())
                {
                    current = inner;
                }
            };
        }
        peel!(device_sent_message);
        peel!(ephemeral_message);
        peel!(view_once_message);
        peel!(view_once_message_v2);
        peel!(view_once_message_v2_extension);
        peel!(document_with_caption_message);
        peel!(edited_message);
        current
    }
}

/// Converts a protocol message to visible content, or `None` for internal
/// traffic. Takes the whole message, wrappers included: view-once media
/// arrives wrapped, and WhatsApp keeps it for the phone, so a linked device
/// shows a placeholder instead of an attachment that cannot be fetched.
pub fn classify(message: &wa::Message) -> Option<Content> {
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
pub fn classify_base(base: &wa::Message) -> Option<Content> {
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
        return Some(sticker_pack_content(pack));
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
pub fn motion_photo_child(base: &wa::Message) -> bool {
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
pub fn group_status_mention(base: &wa::Message) -> bool {
    base.group_status_mention_message.is_set()
}

/// Whether `base` carries the HD copy of a photo or video that was also sent
/// in standard quality. The standard copy is the message, so the HD copy
/// beside it is not a second one.
pub fn hd_copy(base: &wa::Message) -> bool {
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
pub fn motion_clip(base: &wa::Message) -> Option<(String, Vec<u8>)> {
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
pub fn album_media(base: &wa::Message, mut media: Media) -> Media {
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
pub fn pin_action(
    pin: &wa::message::PinInChatMessage,
    duration: Option<u32>,
) -> Option<(String, bool, Option<u32>)> {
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
pub fn reaction_emoji(text: Option<&str>, grouping_key: Option<&str>) -> Option<String> {
    [text, grouping_key]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|emoji| !emoji.is_empty())
        .map(str::to_owned)
}

pub fn message_secret_from_raw(raw: &[u8]) -> Option<Vec<u8>> {
    let message = wa::Message::decode_from_slice(raw).ok()?;
    let base = message.base_message();
    message
        .message_context_info
        .as_option()
        .or(base.message_context_info.as_option())
        .and_then(|context| context.message_secret.clone())
        .filter(|secret| secret.len() == 32)
}

pub fn ensure_message_secret(raw: Vec<u8>, secret: Option<&[u8]>) -> Vec<u8> {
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

/// How a WhatsApp sticker pack message reads in a chat.
pub fn sticker_pack_content(pack: &wa::message::StickerPackMessage) -> Content {
    Content::StickerPack {
        name: pack.name.clone().unwrap_or_default(),
        publisher: pack.publisher.clone().unwrap_or_default(),
        count: pack.stickers.len() as u32,
        caption: pack
            .caption
            .clone()
            .filter(|caption| !caption.trim().is_empty()),
    }
}

pub fn seconds(timestamp: i64) -> i64 {
    if timestamp > 100_000_000_000 {
        timestamp / 1000
    } else {
        timestamp.max(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::prelude::MessageBuilderExt;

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

    #[test]
    fn recognizes_nested_lottie_sticker_and_keeps_its_media_type() {
        let mut sticker = wa::message::StickerMessage::default();
        sticker.mimetype = Some("application/was".to_owned());
        sticker.is_lottie = Some(true);
        sticker.is_animated = Some(true);
        let mut nested = wa::Message::default();
        nested.sticker_message = MessageField::some(sticker);
        let mut wrapper = wa::message::FutureProofMessage::default();
        wrapper.message = MessageField::some(nested);
        let mut message = wa::Message::default();
        message.lottie_sticker_message = MessageField::some(wrapper);
        let content = classify(&message).expect("recognized Lottie");
        assert!(matches!(
            content,
            Content::Sticker { media, animated: true, .. } if media.mime == "application/was"
        ));
        assert!(sticker_of(message.base_message()).is_some());
    }

    #[test]
    fn recognizes_audio_sticker_and_its_sound() {
        let mut audio = wa::message::AudioMessage::default();
        audio.mimetype = Some("audio/ogg; codecs=opus".to_owned());
        let mut sticker = wa::message::StickerMessage::default();
        sticker.mimetype = Some("image/webp".to_owned());
        sticker.audio = Some(wa::message::sticker_message::Audio::AudioMessage(Box::new(
            audio,
        )));
        let mut nested = wa::Message::default();
        nested.sticker_message = MessageField::some(sticker);
        let mut wrapper = wa::message::FutureProofMessage::default();
        wrapper.message = MessageField::some(nested);
        let mut message = wa::Message::default();
        message.audio_sticker_message = MessageField::some(wrapper);
        assert!(matches!(
            classify(&message),
            Some(Content::Sticker { media, audio: Some(_), .. }) if media.mime == "image/webp"
        ));
        let sound = sticker_audio_of(message.base_message()).expect("sound");
        assert_eq!(sound.mimetype.as_deref(), Some("audio/ogg; codecs=opus"));
    }

    #[test]
    fn still_recognizes_regular_webp_stickers() {
        let mut sticker = wa::message::StickerMessage::default();
        sticker.mimetype = Some("image/webp".to_owned());
        let mut message = wa::Message::default();
        message.sticker_message = MessageField::some(sticker);
        assert!(matches!(
            classify(&message),
            Some(Content::Sticker { media, animated: false, .. }) if media.mime == "image/webp"
        ));
    }

    fn poll() -> wa::message::PollCreationMessage {
        let mut poll = wa::message::PollCreationMessage::default();
        poll.name = Some("Where?".into());
        poll.options = vec![{
            let mut option = wa::message::poll_creation_message::Option::default();
            option.option_name = Some("Here".into());
            option
        }];
        poll.selectable_options_count = Some(1);
        poll.hide_participant_name = Some(true);
        poll.end_time = Some(1_800_000_000_000);
        poll
    }

    #[test]
    fn classifies_hidden_voter_name_poll_sent_as_v6() {
        let mut message = wa::Message::default();
        message.poll_creation_message_v6 = MessageField::some(poll());
        assert!(matches!(
            classify(&message),
            Some(Content::Poll { question, options, state, .. })
                if question == "Where?" && options == ["Here"] && state.hide_voter_names
        ));
        assert!(polls::definition(message.base_message()).is_some());
    }

    #[test]
    fn classifies_quiz_poll_sent_as_v5() {
        let mut message = wa::Message::default();
        message.poll_creation_message_v5 = MessageField::some(poll());
        assert!(matches!(classify(&message), Some(Content::Poll { .. })));
    }
}
