//! Reads history sync chunks into rows ready to be archived.

use super::*;

/// Decoded history chunk waiting to be canonicalized and archived.
pub(super) struct ParsedHistory {
    pub(super) chats: Vec<ParsedChat>,
    pub(super) push_names: Vec<(String, String)>,
    pub(super) lids: Vec<(String, String)>,
    /// Recent phone stickers included with history sync.
    pub(super) stickers: Vec<wa::StickerMetadata>,
}

pub(super) struct ParsedChat {
    pub(super) diagnostics: HistoryDiagnostics,
    pub(super) id: String,
    pub(super) name: Option<String>,
    pub(super) unread: Option<u32>,
    /// The phone's unread mark; `None` when the chunk omits it.
    pub(super) marked_unread: Option<bool>,
    /// `None` means the history chunk omitted archive metadata.
    pub(super) archived: Option<bool>,
    pub(super) pinned_at: Option<i64>,
    /// Outer None means the history chunk omitted mute metadata.
    pub(super) muted_until: Option<Option<i64>>,
    /// `None` means the history chunk omitted lock metadata.
    pub(super) locked: Option<bool>,
    pub(super) ephemeral_expiration: Option<u32>,
    pub(super) ephemeral_setting_timestamp: Option<i64>,
    pub(super) last_activity: i64,
    pub(super) pn_jid: Option<String>,
    pub(super) lid_jid: Option<String>,
    /// Whether the phone reports more available history.
    pub(super) more_on_phone: Option<bool>,
    pub(super) messages: Vec<ParsedMessage>,
    pub(super) revoked: Vec<String>,
    pub(super) poll_updates: Vec<HistoryPollUpdate>,
    pub(super) reactions: Vec<HistoryReaction>,
    pub(super) clips: Vec<HistoryClip>,
    pub(super) pins: Vec<HistoryPin>,
}

/// A motion photo's clip from history, filed for its photo.
pub(super) struct HistoryClip {
    pub(super) parent: String,
    pub(super) sender: Option<String>,
    pub(super) from_me: bool,
    pub(super) raw: Vec<u8>,
}

/// Counts only. Never put message keys, bodies, names, or raw protobufs here:
/// this summary is safe to request from a user's ordinary application log.
#[derive(Debug, Default)]
pub(super) struct HistoryDiagnostics {
    pub(super) entries: usize,
    pub(super) missing_envelope: usize,
    pub(super) missing_key: usize,
    pub(super) missing_body: usize,
    pub(super) ciphertext_stubs: usize,
    pub(super) futureproof_body: usize,
    pub(super) edited_wrappers: usize,
    pub(super) edit_snapshots: usize,
    pub(super) rekeyed_edit_snapshots: usize,
    pub(super) invalid_edits: usize,
    pub(super) edit_without_key: usize,
    pub(super) edit_without_body: usize,
    pub(super) encrypted_edits: usize,
    pub(super) other_protocol: usize,
    pub(super) unclassified: usize,
    pub(super) standalone_pins: usize,
    pub(super) pin_metadata: usize,
    pub(super) pin_add_ons: usize,
}

pub(super) struct HistoryPollUpdate {
    pub(super) id: String,
    pub(super) sender: Option<String>,
    pub(super) from_me: bool,
    pub(super) timestamp: i64,
    pub(super) update: wa::message::PollUpdateMessage,
}

/// A pin or unpin the phone's history carries for one message.
pub(super) struct HistoryPin {
    pub(super) target: String,
    pub(super) pinned: bool,
    pub(super) duration_secs: u32,
    pub(super) at: i64,
    /// Who pinned it, for the notice the chat shows.
    pub(super) pinner: crate::archive::Pinner,
}

/// Standalone reaction from history, applied after the parent row is stored.
pub(super) struct HistoryReaction {
    pub(super) target: String,
    pub(super) sender: Option<String>,
    pub(super) from_me: bool,
    pub(super) body: HistoryReactionBody,
    /// When it was sent, in milliseconds.
    pub(super) sent_at: i64,
}

pub(super) enum HistoryReactionBody {
    Plain(String),
    Encrypted { payload: Vec<u8>, iv: Vec<u8> },
}

pub(super) struct ParsedMessage {
    pub(super) id: String,
    pub(super) sender: Option<String>,
    pub(super) from_me: bool,
    pub(super) push_name: Option<String>,
    pub(super) timestamp: i64,
    pub(super) history_order: Option<i64>,
    pub(super) edited: bool,
    pub(super) content: Content,
    pub(super) status: Delivery,
    pub(super) quoted: Option<Quoted>,
    pub(super) reactions: Vec<(Option<String>, bool, String)>,
    pub(super) mentions: Vec<String>,
    pub(super) forwarded: bool,
    pub(super) thumbnail: Option<Vec<u8>>,
    pub(super) raw: Vec<u8>,
    pub(super) poll_secret: Option<Vec<u8>>,
    pub(super) poll_votes: Vec<wa::PollUpdate>,
    /// The phone's per-recipient receipts for one of our messages. A group's
    /// list may name only some of its members.
    pub(super) receipts: Vec<wa::UserReceipt>,
    /// An edit made before linking that history carries encrypted with the
    /// original's secret (#582). The worker opens it before filing, and the
    /// row's body comes from it; one it cannot open is not filed.
    pub(super) sealed_edit: Option<SealedEdit>,
    /// The id the latest edit went out under, when the history entry's own
    /// key names it rather than the message. Receipts may name only it.
    pub(super) edit_id: Option<String>,
}

/// An encrypted MESSAGE_EDIT from history, still to be opened. Its message
/// is filed under the edited message's id, as a full snapshot.
pub(super) struct SealedEdit {
    pub(super) payload: Vec<u8>,
    pub(super) iv: Vec<u8>,
    /// The history entry's own message secret, which may be the original's.
    pub(super) entry_secret: Option<Vec<u8>>,
}

/// Decodes a history chunk off the worker thread.
pub(super) fn parse_history(compressed: &[u8]) -> Result<ParsedHistory, String> {
    let mut stream = HistorySyncStream::new(compressed, MAX_DECOMPRESSED);
    let mut chats = Vec::new();
    loop {
        let conversation = match stream.next_conversation() {
            Ok(Some(conversation)) => conversation,
            Ok(None) => break,
            Err(error) => return Err(error.to_string()),
        };
        chats.push(parse_conversation(conversation));
    }
    let remainder = stream.remainder().map_err(|error| error.to_string())?;
    let push_names = remainder
        .pushnames
        .iter()
        .filter_map(|entry| Some((entry.id.clone()?, entry.pushname.clone()?)))
        .collect();
    let lids = remainder
        .phone_number_to_lid_mappings
        .iter()
        .filter_map(|entry| Some((entry.lid_jid.clone()?, entry.pn_jid.clone()?)))
        .collect();
    Ok(ParsedHistory {
        chats,
        push_names,
        lids,
        stickers: remainder.recent_stickers,
    })
}

/// Gives a history row opened from an encrypted edit the edited body, as a
/// full snapshot: its content, reply, mentions and raw message, keeping the
/// history entry's time and order. False when the body shows nothing.
pub(super) fn fill_from_edit(
    message: &mut ParsedMessage,
    body: &wa::Message,
    secret: Vec<u8>,
) -> bool {
    let Some(content) = classify(body) else {
        return false;
    };
    let base = body.base_message();
    message.content = content;
    message.quoted = history_quote(base);
    message.mentions = recorded_mention_ids(base);
    message.forwarded = forwarded_of(base);
    message.thumbnail = thumbnail_of(base);
    message.raw = body.encode_to_vec();
    message.poll_secret = Some(secret);
    message.edited = true;
    true
}

/// The message a history message replies to, as its context names it.
pub(super) fn history_quote(base: &wa::Message) -> Option<Quoted> {
    let context = context_of(base)?;
    let id = context.stanza_id.clone().filter(|id| !id.is_empty())?;
    let content = context.quoted_message.as_option().and_then(classify);
    Some(Quoted {
        labelled: content.as_ref().map(Content::labelled),
        chat: context.remote_jid.clone(),
        mentions: Vec::new(),
        id,
        sender: context.participant.clone().unwrap_or_default(),
        sender_name: None,
        summary: content.as_ref().map(Content::summary).unwrap_or_default(),
    })
}

/// Converts supported protocol message content into local display types, retaining quoted source metadata.
pub(super) fn parse_conversation(conversation: wa::Conversation) -> ParsedChat {
    let mut diagnostics = HistoryDiagnostics {
        entries: conversation.messages.len(),
        ..Default::default()
    };
    let mut messages = Vec::new();
    let mut revoked = Vec::new();
    let mut poll_updates = Vec::new();
    let mut reactions = Vec::new();
    let mut clips = Vec::new();
    let mut pins = Vec::new();
    let mut newest = 0;
    for entry in &conversation.messages {
        let Some(info) = entry.message.as_option() else {
            diagnostics.missing_envelope += 1;
            continue;
        };
        let Some(key) = info.key.as_option() else {
            diagnostics.missing_key += 1;
            continue;
        };
        let Some(id) = key.id.clone().filter(|id| !id.is_empty()) else {
            diagnostics.missing_key += 1;
            continue;
        };
        let Some(original) = info.message.as_option() else {
            read_attached_history_pins(info, &id, &mut diagnostics, &mut pins);
            // A missed call the phone filed as a bare notice.
            if let Some(content) = info.message_stub_type.and_then(calls::missed_call_stub) {
                let from_me = key.from_me.unwrap_or(false);
                let timestamp = info.message_timestamp.unwrap_or(0) as i64;
                newest = newest.max(timestamp);
                messages.push(ParsedMessage {
                    id,
                    sender: key.participant.clone().or_else(|| key.remote_jid.clone()),
                    from_me,
                    push_name: None,
                    timestamp,
                    history_order: entry
                        .msg_order_id
                        .and_then(|order| i64::try_from(order).ok()),
                    edited: false,
                    content,
                    status: Delivery::None,
                    quoted: None,
                    reactions: Vec::new(),
                    mentions: Vec::new(),
                    forwarded: false,
                    thumbnail: None,
                    raw: Vec::new(),
                    poll_secret: None,
                    poll_votes: Vec::new(),
                    receipts: Vec::new(),
                    sealed_edit: None,
                    edit_id: None,
                });
                continue;
            }
            diagnostics.missing_body += 1;
            diagnostics.ciphertext_stubs += usize::from(
                info.message_stub_type == Some(wa::web_message_info::StubType::CIPHERTEXT),
            );
            diagnostics.futureproof_body += usize::from(info.futureproof_data.is_some());
            continue;
        };
        let from_me = key.from_me.unwrap_or(false);
        let timestamp = info.message_timestamp.unwrap_or(0) as i64;
        newest = newest.max(timestamp);
        let base = original.base_message();
        if let Some(protocol) = base.protocol_message.as_option()
            && protocol.r#type == Some(wa::message::protocol_message::Type::MESSAGE_EDIT)
        {
            diagnostics.edit_without_key += usize::from(
                protocol
                    .key
                    .as_option()
                    .and_then(|key| key.id.as_ref())
                    .is_none_or(String::is_empty),
            );
            diagnostics.edit_without_body += usize::from(protocol.edited_message.is_unset());
        }
        diagnostics.edited_wrappers += usize::from(original.edited_message.is_set());
        diagnostics.encrypted_edits += usize::from(
            base.secret_encrypted_message
                .as_option()
                .is_some_and(|envelope| {
                    envelope.secret_enc_type
                        == Some(wa::message::secret_encrypted_message::SecretEncType::MESSAGE_EDIT)
                }),
        );
        let envelope_id = id.clone();
        // In history MESSAGE_EDIT is a complete snapshot: the outer key is
        // the latest edit's key, while protocol.key names the original bubble.
        // Keep the history envelope's timestamp/order and use the target id.
        // WA Web does this in WAWebParseHistorySyncProtocolMessageEditProto.
        let snapshot = base.protocol_message.as_option().and_then(|protocol| {
            (protocol.r#type == Some(wa::message::protocol_message::Type::MESSAGE_EDIT))
                .then_some(protocol)
                .and_then(|protocol| {
                    let target = protocol
                        .key
                        .as_option()?
                        .id
                        .as_deref()
                        .filter(|id| !id.is_empty())?;
                    Some((target, protocol.edited_message.as_option()?))
                })
        });
        diagnostics.rekeyed_edit_snapshots +=
            usize::from(snapshot.is_some_and(|(target, _)| target != id));
        let (id, message) = snapshot.map_or((id, original), |(target, edited)| {
            (target.to_owned(), edited)
        });
        let edited = snapshot.is_some() || original.edited_message.is_set();
        diagnostics.edit_snapshots += usize::from(snapshot.is_some());
        // An edit WhatsApp encrypted with the original's secret: the worker
        // opens it, and it is filed under the original's id like the plain
        // snapshots above (#582).
        let sealed = snapshot
            .is_none()
            .then(|| extract_envelope(base))
            .flatten()
            .and_then(|envelope| {
                let target = envelope.target_id().filter(|id| !id.is_empty())?;
                Some((
                    target.to_owned(),
                    SealedEdit {
                        payload: envelope.enc_payload.to_vec(),
                        iv: envelope.enc_iv.to_vec(),
                        entry_secret: info.message_secret.clone(),
                    },
                ))
            });
        let (id, edited, sealed) = match sealed {
            Some((target, sealed)) => (target, true, Some(sealed)),
            None => (id, edited, None),
        };
        read_attached_history_pins(info, &id, &mut diagnostics, &mut pins);
        let base = message.base_message();
        if let Some(protocol) = base.protocol_message.as_option() {
            if protocol.r#type == Some(wa::message::protocol_message::Type::MESSAGE_EDIT) {
                diagnostics.invalid_edits += 1;
            } else {
                diagnostics.other_protocol += 1;
            }
            if protocol.r#type == Some(wa::message::protocol_message::Type::REVOKE)
                && let Some(target) = protocol.key.as_option().and_then(|key| key.id.clone())
            {
                revoked.push(target);
            }
            continue;
        }
        let sender = info
            .participant
            .clone()
            .or_else(|| key.participant.clone())
            .filter(|sender| !sender.is_empty())
            .or_else(|| key.remote_jid.clone());
        if let Some(reaction) = base.reaction_message.as_option() {
            if let Some(target) = reaction
                .key
                .as_option()
                .and_then(|key| key.id.clone())
                .filter(|id| !id.is_empty())
            {
                reactions.push(HistoryReaction {
                    target,
                    sender,
                    from_me,
                    body: HistoryReactionBody::Plain(
                        reaction_emoji(reaction.text.as_deref(), reaction.grouping_key.as_deref())
                            .unwrap_or_default(),
                    ),
                    sent_at: reaction
                        .sender_timestamp_ms
                        .unwrap_or(timestamp.saturating_mul(1000)),
                });
            }
            continue;
        }
        if base.enc_reaction_message.is_set() {
            if let Some(enc) = base.enc_reaction_message.as_option()
                && let Some(target) = enc
                    .target_message_key
                    .as_option()
                    .and_then(|key| key.id.clone())
                    .filter(|id| !id.is_empty())
                && let (Some(payload), Some(iv)) = (enc.enc_payload.clone(), enc.enc_iv.clone())
            {
                reactions.push(HistoryReaction {
                    target,
                    sender,
                    from_me,
                    body: HistoryReactionBody::Encrypted { payload, iv },
                    sent_at: timestamp.saturating_mul(1000),
                });
            }
            continue;
        }
        if let Some(pin) = base.pin_in_chat_message.as_option() {
            diagnostics.standalone_pins += 1;
            let duration = base
                .message_context_info
                .as_option()
                .and_then(|context| context.message_add_on_duration_in_secs)
                .unwrap_or(0);
            if let Some((target, pinned, duration_secs)) = pin_action(pin, duration) {
                pins.push(HistoryPin {
                    target,
                    pinned,
                    duration_secs,
                    at: timestamp,
                    pinner: crate::archive::Pinner {
                        by_me: from_me,
                        sender: sender.clone().unwrap_or_default(),
                    },
                });
            }
            continue;
        }
        if let Some(update) = base.poll_update_message.as_option() {
            poll_updates.push(HistoryPollUpdate {
                id,
                sender,
                from_me,
                timestamp,
                update: update.clone(),
            });
            continue;
        }
        if let Some((parent, raw)) = motion_clip(base) {
            clips.push(HistoryClip {
                parent,
                sender,
                from_me,
                raw,
            });
            continue;
        }
        let content = match classify(message) {
            Some(content) => Some(content),
            // A placeholder the opened edit replaces.
            None if sealed.is_some() => Some(Content::Unsupported {
                what: "edited message".into(),
            }),
            None => None,
        };
        let Some(mut content) = content else {
            diagnostics.unclassified += 1;
            continue;
        };
        // Normalizing an edit must not remove an outer view-once restriction.
        if original.is_view_once()
            && let Some(kind) = crate::model::OnceMedia::of(&content)
        {
            content = Content::PhoneOnly {
                view_once: true,
                live_location: false,
                once: Some(kind),
            };
        }
        if matches!(content, Content::LiveLocation { .. })
            && let Some(last) = info.final_live_location.as_option()
        {
            content = finished_live_location(last, timestamp);
        }
        use wa::web_message_info::Status;
        let mut status = if from_me {
            match info.status {
                Some(Status::READ) => Delivery::Read,
                Some(Status::PLAYED) => Delivery::Played,
                Some(Status::DELIVERY_ACK) => Delivery::Delivered,
                Some(Status::SERVER_ACK) => Delivery::Sent,
                Some(Status::PENDING) => Delivery::Pending,
                Some(Status::ERROR) => Delivery::Failed,
                _ => Delivery::Sent,
            }
        } else if info.status == Some(Status::PLAYED) {
            // We played their voice message on another device.
            Delivery::Played
        } else {
            Delivery::None
        };
        // A group's individual receipts may be only a partial list. Only the
        // phone's aggregate status proves delivery/read for historical groups.
        // A zero receipt time proves nothing: WhatsApp sends one when a
        // contact does not share read receipts.
        if from_me
            && ChatKind::from_id(&conversation.id) != ChatKind::Group
            && status < Delivery::Read
        {
            if info
                .user_receipt
                .iter()
                .any(|receipt| receipt.read_timestamp.is_some_and(|at| at > 0))
            {
                status = Delivery::Read;
            } else if status < Delivery::Delivered
                && info
                    .user_receipt
                    .iter()
                    .any(|receipt| receipt.receipt_timestamp.is_some_and(|at| at > 0))
            {
                status = Delivery::Delivered;
            }
        }
        let quoted = history_quote(base);
        let reactions = info
            .reactions
            .iter()
            .filter_map(|reaction| {
                let text =
                    reaction_emoji(reaction.text.as_deref(), reaction.grouping_key.as_deref())?;
                let key = reaction.key.as_option();
                let from_me = key.and_then(|key| key.from_me).unwrap_or(false);
                let who = key.and_then(|key| key.participant.clone());
                Some((who, from_me, text))
            })
            .collect();
        let id_changed = id != envelope_id;
        messages.push(ParsedMessage {
            id,
            sender,
            from_me,
            push_name: non_empty(&info.push_name),
            timestamp,
            history_order: entry
                .msg_order_id
                .and_then(|order| i64::try_from(order).ok()),
            edited,
            content,
            status,
            quoted,
            reactions,
            mentions: recorded_mention_ids(base),
            forwarded: forwarded_of(base),
            thumbnail: thumbnail_of(base),
            raw: if original.is_view_once() {
                original
            } else {
                message
            }
            .encode_to_vec(),
            // An opened edit's secret is the one that opened it.
            poll_secret: if sealed.is_some() {
                None
            } else {
                info.message_secret.clone().or_else(|| {
                    original
                        .message_context_info
                        .as_option()
                        .and_then(|context| context.message_secret.clone())
                        .or_else(|| {
                            original
                                .base_message()
                                .message_context_info
                                .as_option()
                                .and_then(|context| context.message_secret.clone())
                        })
                })
            },
            poll_votes: info.poll_updates.clone(),
            receipts: if from_me {
                info.user_receipt.clone()
            } else {
                Vec::new()
            },
            sealed_edit: sealed,
            edit_id: (from_me && id_changed).then_some(envelope_id),
        });
    }
    let last_activity = conversation
        .conversation_timestamp
        .or(conversation.last_msg_timestamp)
        .map(|timestamp| timestamp as i64)
        .unwrap_or(0)
        .max(newest);
    use wa::conversation::EndOfHistoryTransferType as End;
    let more_on_phone = conversation
        .end_of_history_transfer_type
        .and_then(|end| match end {
            End::COMPLETE_BUT_MORE_MESSAGES_REMAIN_ON_PRIMARY
            | End::COMPLETE_ON_DEMAND_SYNC_BUT_MORE_MSG_REMAIN_ON_PRIMARY => Some(true),
            End::COMPLETE_AND_NO_MORE_MESSAGE_REMAIN_ON_PRIMARY
            | End::COMPLETE_ON_DEMAND_SYNC_WITH_MORE_MSG_ON_PRIMARY_BUT_NO_ACCESS => Some(false),
            // A transfer type added after this was written says nothing either way.
            _ => None,
        });
    ParsedChat {
        diagnostics,
        id: conversation.id.clone(),
        name: non_empty(&conversation.display_name).or_else(|| non_empty(&conversation.name)),
        unread: conversation.unread_count,
        marked_unread: conversation.marked_as_unread,
        archived: conversation.archived,
        pinned_at: conversation.pinned.map(|when| i64::from(when) * 1000),
        muted_until: conversation.mute_end_time.map(|end| {
            // Zero explicitly clears a history mute; a wrapped -1 means
            // indefinite. Absence of the field must preserve existing state.
            (end != 0).then(|| seconds(end as i64))
        }),
        ephemeral_expiration: conversation.ephemeral_expiration,
        ephemeral_setting_timestamp: conversation.ephemeral_setting_timestamp,
        locked: conversation.locked,
        last_activity,
        pn_jid: conversation.pn_jid.clone(),
        lid_jid: conversation.lid_jid.clone(),
        more_on_phone,
        messages,
        revoked,
        clips,
        poll_updates,
        reactions,
        pins,
    }
}

/// A history snapshot can attach a pin to the message it affects. Use the
/// message's archive id, which may differ from the outer key for an edit.
/// The add-on key, when present, names the action and its author.
pub(super) fn read_attached_history_pins(
    info: &wa::WebMessageInfo,
    target: &str,
    diagnostics: &mut HistoryDiagnostics,
    pins: &mut Vec<HistoryPin>,
) {
    let snapshot_pin = |pinned, server_ms, sender_ms, duration, actor: Option<&wa::MessageKey>| {
        // Use the action's time to order replays and calculate expiry. The
        // parent may be months older than its pin and cannot supply this time.
        let at = [server_ms, sender_ms]
            .into_iter()
            .flatten()
            .map(|ms: i64| ms / 1000)
            .find(|&at| at > 0)?;
        let actor = actor.filter(|key| {
            key.id
                .as_deref()
                .is_some_and(|id| !id.is_empty() && id != target)
        });
        Some(HistoryPin {
            target: target.to_owned(),
            pinned,
            duration_secs: duration,
            at,
            pinner: crate::archive::Pinner {
                by_me: actor.and_then(|key| key.from_me).unwrap_or(false),
                sender: actor
                    .and_then(|key| key.participant.clone().or_else(|| key.remote_jid.clone()))
                    .unwrap_or_default(),
            },
        })
    };
    let duration_of =
        |context: &wa::MessageAddOnContextInfo| context.message_add_on_duration_in_secs;

    if let Some(pin) = info.pin_in_chat.as_option() {
        diagnostics.pin_metadata += 1;
        use wa::pin_in_chat::Type;
        let pinned = match pin.r#type {
            Some(Type::PinForAll) => Some(true),
            Some(Type::UnpinForAll) => Some(false),
            _ => None,
        };
        if let Some(pinned) = pinned {
            pins.extend(snapshot_pin(
                pinned,
                pin.server_timestamp_ms,
                pin.sender_timestamp_ms,
                pin.message_add_on_context_info
                    .as_option()
                    .and_then(duration_of)
                    .unwrap_or(0),
                pin.key.as_option(),
            ));
        }
    }
    for add_on in &info.message_add_ons {
        if add_on.message_add_on_type != Some(wa::message_add_on::MessageAddOnType::PinInChat) {
            continue;
        }
        diagnostics.pin_add_ons += 1;
        let Some(message) = add_on
            .message_add_on
            .as_option()
            .map(BaseMessage::base_message)
        else {
            continue;
        };
        let Some(pin) = message.pin_in_chat_message.as_option() else {
            continue;
        };
        use wa::message::pin_in_chat_message::Type;
        let pinned = match pin.r#type {
            Some(Type::PinForAll) => true,
            Some(Type::UnpinForAll) => false,
            _ => continue,
        };
        if pin.key.as_option().and_then(|key| key.id.as_deref()) != Some(target) {
            continue;
        }
        let duration = add_on
            .add_on_context_info
            .as_option()
            .and_then(duration_of)
            .or_else(|| {
                message
                    .message_context_info
                    .as_option()
                    .and_then(|context| context.message_add_on_duration_in_secs)
            })
            .unwrap_or(0);
        pins.extend(snapshot_pin(
            pinned,
            add_on.server_timestamp_ms,
            add_on.sender_timestamp_ms.or(pin.sender_timestamp_ms),
            duration,
            add_on.message_add_on_key.as_option(),
        ));
    }
}
