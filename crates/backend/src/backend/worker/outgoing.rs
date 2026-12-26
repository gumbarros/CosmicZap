//! Builds the protobufs of outgoing messages and hands them to the library.

use super::*;

pub(super) fn apply_ephemeral_expiration(
    message: &mut wa::Message,
    expiration: Option<u32>,
) -> Option<u32> {
    let expiration = expiration.filter(|expiration| *expiration > 0)?;
    message
        .set_ephemeral_expiration(expiration)
        .then_some(expiration)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn send_outgoing(
    client: Arc<Client>,
    commands: mpsc::UnboundedSender<Command>,
    chat: ChatId,
    jid: Jid,
    id: String,
    message: wa::Message,
    ephemeral_expiration: Option<u32>,
    done: Option<oneshot::Sender<()>>,
) {
    let result = async {
        if jid.is_group() {
            // Uses whatsapp-rust's send cache; only a miss queries the server,
            // exactly as encryption would. No separate burst of metadata queries.
            let group = client
                .groups()
                .routing_info(&jid)
                .await
                .map_err(|error| error.to_string())?;
            let lids = group
                .participants
                .iter()
                .filter(|jid| jid.is_lid())
                .filter_map(|lid| {
                    group
                        .phone_jid_for_lid_user(lid.user_base())
                        .map(|pn| (lid.user_base().to_owned(), pn.user_base().to_owned()))
                })
                .collect();
            let recipients = group
                .participants
                .iter()
                .map(Jid::to_non_ad_string)
                .collect();
            let (stored, mut saved) = mpsc::unbounded_channel();
            commands
                .send(Command::GroupRecipients {
                    chat: chat.clone(),
                    id: id.clone(),
                    recipients,
                    lids,
                    stored,
                })
                .map_err(|_| "The application is shutting down".to_owned())?;
            if saved.recv().await != Some(true) {
                return Err("Could not save the group message recipients".to_owned());
            }
        }
        let message_id = whatsapp_rust::MessageId::new(&id).map_err(|error| error.to_string())?;
        let mut options = SendOptions::default().with_message_id(message_id);
        if let Some(expiration) = ephemeral_expiration {
            options = options.with_ephemeral_expiration(expiration);
        }
        client
            .send(whatsapp_rust::SendRequest::new(&jid, message).with_options(options))
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }
    .await;
    if let Some(done) = done {
        let _ = done.send(());
    }
    let _ = commands.send(Command::Sent {
        chat,
        id,
        error: result.err(),
    });
}

/// Builds a text body with optional quote and mention context.
///
/// [`crate::mentions::ALL_ID`] in `mentions` sets the everyone bit and is not
/// written as a participant JID.
pub(super) fn outgoing_text(
    text: String,
    mut context: Option<wa::ContextInfo>,
    mentions: &[String],
) -> wa::Message {
    let (jids, mention_all) = participant_mentions(mentions);
    if !jids.is_empty() || mention_all {
        let ctx = context.get_or_insert_default();
        if !jids.is_empty() {
            ctx.mentioned_jid = jids;
        }
        if mention_all {
            ctx.non_jid_mentions = Some(crate::mentions::with_flag(ctx.non_jid_mentions));
        }
    }
    match context {
        Some(context) => wa::Message::text_with_context(text, context),
        None => wa::Message::text(text),
    }
}

/// Puts a link preview on an outgoing text, keeping its quote and mentions.
/// `matched` is the link as it appears in the text.
pub(super) fn attach_preview(
    message: &mut wa::Message,
    matched: &str,
    preview: &crate::model::ComposedPreview,
) {
    use wa::message::extended_text_message::PreviewType;
    let mut extended = message.extended_text_message.take().unwrap_or_default();
    if let Some(text) = message.conversation.take() {
        extended.text = Some(text);
    }
    extended.matched_text = Some(matched.to_owned());
    extended.title = preview.preview.title.clone();
    extended.description = preview.preview.description.clone();
    if let Some(bytes) = &preview.thumbnail {
        let size = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok());
        extended.jpeg_thumbnail = Some(bytes.clone());
        extended.thumbnail_width = size.map(|(width, _)| width);
        extended.thumbnail_height = size.map(|(_, height)| height);
    }
    extended.preview_type = Some(PreviewType::NONE);
    message.extended_text_message = MessageField::some(extended);
}

/// JIDs to put in `mentioned_jid`, and whether everyone should be notified.
pub(super) fn participant_mentions(mentions: &[String]) -> (Vec<String>, bool) {
    let mention_all = mentions.iter().any(|id| id == crate::mentions::ALL_ID);
    let jids = mentions
        .iter()
        .filter(|id| id.as_str() != crate::mentions::ALL_ID)
        .cloned()
        .collect();
    (jids, mention_all)
}

/// Drops the everyone notify bit from a context and from the message it quotes.
pub(super) fn silence_everyone(context: &mut wa::ContextInfo) {
    context.non_jid_mentions = crate::mentions::without_flag(context.non_jid_mentions);
    let Some(quoted) = context.quoted_message.as_option_mut() else {
        return;
    };
    // Quotes may retain protocol wrappers, while set_context_info operates on
    // the core body. Keep that body when replacing the quoted copy.
    let mut base = quoted.base_message().clone();
    let Some(mut inner) = context_of(&base).cloned() else {
        return;
    };
    let silenced = crate::mentions::without_flag(inner.non_jid_mentions);
    if silenced == inner.non_jid_mentions {
        return;
    }
    inner.non_jid_mentions = silenced;
    if base.set_context_info(inner) {
        *quoted = base;
    }
}

/// A name on one line: a newline would end a vCard property early.
pub(super) fn card_line(name: &str) -> String {
    name.split(char::is_control)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The vCard of a contact sent as a card: a name and a mobile number tagged with
/// its WhatsApp account, which is how WhatsApp builds one.
pub(super) fn contact_vcard(name: &str, phone: &str) -> String {
    // `\`, `;` and `,` separate or escape parts of a vCard value.
    let name = card_line(name)
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,");
    format!(
        "BEGIN:VCARD\nVERSION:3.0\nN:;{name};;;\nFN:{name}\nTEL;type=CELL;waid={phone}:+{phone}\nEND:VCARD"
    )
}

pub(super) fn outgoing_contact(name: &str, vcard: &str) -> wa::Message {
    let mut message = wa::Message::default();
    let mut contact = wa::message::ContactMessage::default();
    contact.display_name = Some(name.to_owned());
    contact.vcard = Some(vcard.to_owned());
    message.contact_message = MessageField::some(contact);
    message
}

/// A location message: the coordinates and nothing else, because a computer
/// has no place name to send. A quote rides inside the location, where a
/// phone puts it.
pub(super) fn outgoing_location(
    latitude: f64,
    longitude: f64,
    context: Option<wa::ContextInfo>,
) -> wa::Message {
    let mut message = wa::Message::default();
    let mut location = wa::message::LocationMessage::default();
    location.degrees_latitude = Some(latitude);
    location.degrees_longitude = Some(longitude);
    message.location_message = MessageField::some(location);
    if let Some(context) = context {
        let _ = message.set_context_info(context);
    }
    message
}

/// A group member as their message's own key names them, for an admin
/// revoke. The archive files a member under their phone number once it is
/// known, but a group that addresses its members by privacy id (LID) keyed
/// the message with that id, and a revoke naming the number matches nothing
/// on the other devices: WhatsApp accepts it and nobody's copy goes away.
pub(super) async fn original_participant(
    client: &Client,
    group: &Jid,
    sender: Jid,
    known_lid: Option<String>,
) -> Result<Jid, String> {
    if !sender.is_pn() {
        return Ok(sender);
    }
    // Without the group's addressing mode the number might name nobody, and
    // WhatsApp would accept a revoke that deletes nothing: better to say so.
    let routing = client
        .groups()
        .routing_info(group)
        .await
        .map_err(|error| format!("could not read the group: {error}"))?;
    let mut lid = routing
        .lid_user_for_phone_user(&sender.user)
        .map(|lid| lid.to_string());
    if lid.is_none() && routing.addressing_mode == AddressingMode::Lid {
        lid = client
            .get_lid_pn_entry(&sender)
            .await
            .ok()
            .flatten()
            .map(|entry| entry.lid.to_string())
            .or(known_lid);
    }
    keyed_participant(sender, routing.addressing_mode, lid.as_deref())
        .ok_or_else(|| "unknown sender".to_owned())
}

/// The participant a group message was keyed with: the member's privacy id
/// in a group addressed by privacy ids, otherwise the id the archive has.
/// None when that privacy id is unknown: WhatsApp would accept a revoke
/// naming the number, and nobody's copy would go.
pub(super) fn keyed_participant(
    sender: Jid,
    mode: AddressingMode,
    lid: Option<&str>,
) -> Option<Jid> {
    if mode == AddressingMode::Lid && sender.is_pn() {
        lid.map(Jid::lid)
    } else {
        Some(sender)
    }
}

/// Copies a sent attachment to media storage and builds its archive row.
/// Attaches a reply's quote to a prepared attachment, then builds its
/// outgoing row like [`file_outbound`]. An attachment that cannot carry the
/// quote is not sent at all.
#[allow(clippy::too_many_arguments)]
pub(super) async fn quoted_outbound(
    client: &Client,
    chat: &str,
    me: &str,
    dir: &Path,
    mut prepared: Prepared,
    caption: Option<String>,
    mentions: Vec<String>,
    quote: Option<(wa::ContextInfo, Quoted)>,
) -> Result<(Message, Vec<u8>), String> {
    let shown = attach_quote(&mut prepared.message, quote)?;
    let (mut row, raw) = file_outbound(client, chat, me, dir, prepared, caption, mentions).await?;
    row.quoted = shown;
    Ok((row, raw))
}

/// What a reply quotes of a view-once message, whose body this device never
/// had: an empty view-once message of its kind, so that WhatsApp draws the
/// quote as it draws one made on the phone. Nothing says which kind a bare
/// placeholder was, so its quote is a photo's, the commonest.
pub(super) fn quoted_view_once(kind: Option<crate::model::OnceMedia>) -> wa::Message {
    use crate::model::OnceMedia;
    use whatsapp_rust::prelude::MessageField;
    let mut inner = wa::Message::default();
    match kind {
        Some(OnceMedia::Video) => {
            let mut video = wa::message::VideoMessage::default();
            video.view_once = Some(true);
            inner.video_message = MessageField::some(video);
        }
        Some(kind @ (OnceMedia::Voice | OnceMedia::Audio)) => {
            let mut audio = wa::message::AudioMessage::default();
            audio.view_once = Some(true);
            audio.ptt = Some(kind == OnceMedia::Voice);
            inner.audio_message = MessageField::some(audio);
        }
        Some(OnceMedia::Photo) | None => {
            let mut image = wa::message::ImageMessage::default();
            image.view_once = Some(true);
            inner.image_message = MessageField::some(image);
        }
    }
    let mut wrapper = wa::message::FutureProofMessage::default();
    wrapper.message = MessageField::some(inner);
    let mut message = wa::Message::default();
    message.view_once_message_v2 = MessageField::some(wrapper);
    message
}

/// Puts a reply's quote on an outgoing message, returning what the reply's
/// row shows. A message kind that cannot carry a quote is an error.
pub(super) fn attach_quote(
    message: &mut wa::Message,
    quote: Option<(wa::ContextInfo, Quoted)>,
) -> Result<Option<Quoted>, String> {
    let Some((context, shown)) = quote else {
        return Ok(None);
    };
    if !message.set_context_info(context) {
        return Err("Could not attach the reply context".to_owned());
    }
    Ok(Some(shown))
}

/// Mentions people in an attachment, keeping a reply context it carries.
///
/// [`crate::mentions::ALL_ID`] sets the everyone bit and is left out of
/// `mentioned_jid`.
pub(super) fn add_mentions(message: &mut wa::Message, mentions: &[String]) {
    let (jids, mention_all) = participant_mentions(mentions);
    if jids.is_empty() && !mention_all {
        return;
    }
    let mut context = context_of(message).cloned().unwrap_or_default();
    if !jids.is_empty() {
        context.mentioned_jid = jids;
    }
    if mention_all {
        context.non_jid_mentions = Some(crate::mentions::with_flag(context.non_jid_mentions));
    }
    message.set_context_info(context);
}

/// Marks a prepared photo for WhatsApp's view-once send path. The protocol
/// library recognizes this field when it builds the outgoing stanza metadata.
pub(super) fn mark_view_once_photo(prepared: &mut Prepared) -> Result<(), String> {
    if !matches!(&prepared.content, Content::Image { .. }) {
        return Err("View once is only available for photos".to_owned());
    }
    let Some(image) = prepared.message.image_message.as_option_mut() else {
        return Err("View once is only available for photos".to_owned());
    };
    image.view_once = Some(true);
    Ok(())
}

/// Keeps the outgoing photo's thumbnail on the wire, but out of its local archive.
/// Prepared attachments carry their photo directly in `image_message`.
pub(super) fn attachment_archive_raw(message: &wa::Message) -> Vec<u8> {
    if message.is_view_once() {
        let mut archived = message.clone();
        if let Some(image) = archived.image_message.as_option_mut() {
            image.jpeg_thumbnail = None;
        }
        archived.encode_to_vec()
    } else {
        message.encode_to_vec()
    }
}

pub(in crate::backend) async fn file_outbound(
    client: &Client,
    chat: &str,
    me: &str,
    dir: &Path,
    mut prepared: Prepared,
    caption: Option<String>,
    mentions: Vec<String>,
) -> Result<(Message, Vec<u8>), String> {
    if let Some(caption) = caption.filter(|caption| !caption.trim().is_empty()) {
        match &mut prepared.content {
            Content::Image { caption: slot, .. }
            | Content::Video { caption: slot, .. }
            | Content::Document { caption: slot, .. } => *slot = Some(caption.clone()),
            _ => {}
        }
        if let Some(image) = prepared.message.image_message.as_option_mut() {
            image.caption = Some(caption.clone());
        }
        if let Some(video) = prepared.message.video_message.as_option_mut() {
            video.caption = Some(caption.clone());
        }
        if let Some(document) = prepared.message.document_message.as_option_mut() {
            document.caption = Some(caption);
        }
    }
    add_mentions(&mut prepared.message, &mentions);
    let id = client.generate_message_id().into_string();
    let mut content = prepared.content;
    let thumbnail = if prepared.message.is_view_once() {
        let once = crate::model::OnceMedia::of(&content)
            .filter(|kind| *kind == crate::model::OnceMedia::Photo)
            .ok_or_else(|| "View once is only available for photos".to_owned())?;
        content = Content::PhoneOnly {
            view_once: true,
            live_location: false,
            once: Some(once),
        };
        None
    } else {
        let path = media_path(
            dir,
            chat,
            &id,
            &prepared.mime,
            prepared.file_name.as_deref(),
        );
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|error| error.to_string())?;
        tokio::fs::write(&path, &prepared.bytes)
            .await
            .map_err(|error| error.to_string())?;
        if let Some(media) = content.media_mut() {
            media.path = Some(path);
        }
        prepared.thumbnail
    };
    let row = Message {
        id,
        chat: chat.to_owned(),
        sender: me.to_owned(),
        sender_name: None,
        from_me: true,
        timestamp: crate::util::now(),
        content,
        status: Delivery::Pending,
        delivered_at: None,
        read_at: None,
        quoted: None,
        reactions: Vec::new(),
        history_order: None,
        edited: false,
        mentions: mentions
            .into_iter()
            .filter_map(|id| {
                if id == crate::mentions::ALL_ID {
                    return Some(crate::mentions::everyone_ref());
                }
                let user = id.split('@').next()?.to_owned();
                (!user.is_empty()).then_some(MentionRef { user, id })
            })
            .collect(),
        forwarded: false,
        thumbnail,
    };
    Ok((row, prepared.message.encode_to_vec()))
}
