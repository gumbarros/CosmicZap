//! Archives incoming messages.

use super::*;

impl Worker {
    pub(super) fn ingest(&mut self, message: &Arc<wa::Message>, info: &MessageInfo) {
        self.learn_source(&info.source);
        if info.source.chat.is_status_broadcast() {
            self.ingest_status(message, info);
            return;
        }
        let Some(chat) = self.message_chat(info) else {
            log::debug!("a broadcast-list message without its sender was not filed");
            return;
        };
        // A list's disappearing timer is not that of the chat its messages
        // are filed in.
        let list = received_through_list(&info.source);
        let from_me = info.source.is_from_me;
        let sender = if from_me {
            self.me()
        } else if list.is_some() {
            // The person whose chat it is, even when it came back without
            // its sender.
            chat.clone()
        } else {
            self.canonical(&info.source.sender)
        };
        let push_name = (!info.push_name.is_empty()).then(|| info.push_name.clone());
        let base = message.base_message();
        // Our phone's reaction to a contact's list message names the list,
        // and the message is in the chat with them.
        let chat = if from_me
            && info.source.chat.is_broadcast_list()
            && let Some(target) = reaction_target(base)
            && let Ok(Some(filed)) = self
                .archive
                .broadcast_list_chat(&info.source.chat.to_non_ad_string(), &target)
        {
            filed
        } else {
            chat
        };
        // An edit, a deletion or a reaction naming a message an earlier
        // version left in the list chat finds it there.
        let chat = match (&list, message_target(base)) {
            (Some(list), Some(target))
                if matches!(self.archive.message(&chat, &target), Ok(None))
                    && matches!(self.archive.message(list, &target), Ok(Some(_))) =>
            {
                list.clone()
            }
            _ => chat,
        };
        if let Some(expiration) = base.get_ephemeral_expiration()
            && list.is_none()
            && self
                .archive
                .ephemeral_expiration(&chat)
                .ok()
                .flatten()
                .is_none()
        {
            self.ensure_chat(&chat, push_name.as_deref());
            let _ = self.archive.set_ephemeral(&chat, expiration, 0);
        }

        if let Some(protocol) = base.protocol_message.as_option() {
            use wa::message::protocol_message::Type;
            if protocol.r#type == Some(Type::EPHEMERAL_SETTING) {
                if list.is_some() {
                    return;
                }
                if let Some(expiration) = protocol.ephemeral_expiration {
                    let timestamp = protocol
                        .ephemeral_setting_timestamp
                        .unwrap_or_else(|| info.timestamp.as_secs());
                    let used_fallback = protocol.ephemeral_setting_timestamp.is_none();
                    // Message removal does not order a timer setting, so a
                    // newer setting that predates a clear still applies. Only
                    // a chat removed outright is not brought back by one.
                    if self.archive.chat(&chat).ok().flatten().is_none()
                        && self.predates_removal(&chat, timestamp)
                    {
                        return;
                    }
                    self.ensure_chat(&chat, push_name.as_deref());
                    let accepted = self
                        .archive
                        .set_ephemeral(&chat, expiration, timestamp)
                        .unwrap_or(false);
                    log::debug!(
                        target: "cosmiczap_backend::disappearing",
                        "protocol timer update: duration={expiration}s timestamp={timestamp} fallback_timestamp={used_fallback} accepted={accepted}"
                    );
                    if accepted {
                        self.file_timer_notice(
                            &chat,
                            &format!("{}{}", crate::model::TIMER_NOTICE_PREFIX, info.id),
                            sender.clone(),
                            from_me,
                            timestamp,
                            expiration,
                            push_name.as_deref(),
                        );
                        self.emit_chat(&chat);
                    }
                } else {
                    log::debug!(
                        target: "cosmiczap_backend::disappearing",
                        "protocol timer update missing expiration"
                    );
                }
                return;
            }
            let Some(target) = protocol.key.as_option().and_then(|key| key.id.clone()) else {
                return;
            };
            match protocol.r#type {
                Some(Type::REVOKE) => {
                    let old = self.archive.message(&chat, &target).ok().flatten();
                    // A late answer to an edit or a delete for everyone sent
                    // from here must not replace what the phone did since.
                    self.edits.latest.remove(&(chat.clone(), target.clone()));
                    if self.revoke_here(&chat, &target) {
                        self.emit_message(&chat, &target);
                        self.emit_chat(&chat);
                        self.media_changed(&chat, old.as_ref().map(|old| &old.content), None);
                    }
                }
                Some(Type::MESSAGE_EDIT) => {
                    if from_me {
                        self.record_edit_id(&chat, &info.id, &target);
                    }
                    self.edits.latest.remove(&(chat.clone(), target.clone()));
                    if let Some(edited) = protocol.edited_message.as_option()
                        && let Some(mut content) = classify(edited)
                    {
                        let mentions =
                            self.mentions_of(&recorded_mention_ids(edited.base_message()));
                        // A caption edit carries only the caption: apply it to
                        // the stored copy so the attachment keeps its name, size
                        // and downloaded file. Any other edit replaces the
                        // content, keeping only downloaded media.
                        let existing = self.archive.message(&chat, &target).ok().flatten();
                        if let Some(existing) = &existing {
                            let mut captioned = existing.content.clone();
                            if captioned.apply_caption_edit(&content) {
                                content = captioned;
                            } else {
                                content.keep_local_paths(&existing.content);
                                content.keep_attachment_details(&existing.content);
                            }
                        }
                        if let Ok(true) = self
                            .archive
                            .set_edited_content(&chat, &target, &content, &mentions)
                        {
                            self.emit_message(&chat, &target);
                            self.emit_chat(&chat);
                            self.media_changed(
                                &chat,
                                existing.as_ref().map(|existing| &existing.content),
                                Some(&content),
                            );
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if let Some(reaction) = base.reaction_message.as_option() {
            self.store_plain_reaction(
                &chat,
                &sender,
                from_me,
                reaction,
                info.timestamp.as_millis(),
            );
            return;
        }
        if base.enc_reaction_message.is_set() {
            self.store_enc_reaction(&chat, &sender, from_me, base, info.timestamp.as_millis());
            return;
        }
        if let Some(update) = base.poll_update_message.as_option() {
            self.ingest_poll_vote(
                &chat,
                &info.id,
                &info.source.sender.to_non_ad_string(),
                from_me,
                info.timestamp.as_secs(),
                update,
            );
            return;
        }
        if let Some(pin) = base.pin_in_chat_message.as_option() {
            self.ingest_pin(&chat, pin, base, info.timestamp.as_secs(), &sender, from_me);
            return;
        }
        if self.update_live_location(&chat, &sender, base, info) {
            return;
        }
        if let Some((parent, clip)) = motion_clip(base) {
            self.file_motion_clip(&chat, &parent, &sender, &clip);
            return;
        }
        let Some(mut content) = classify(message) else {
            return;
        };
        if let Content::PhoneOnly { live_location, .. } = &mut content
            && info.media_type == Some(EncMediaType::LiveLocation)
        {
            *live_location = true;
            if self.absorb_masked_live_location(&chat, &sender, &info.id, info) {
                return;
            }
        }
        let quoted = self.quoted_of(base);
        let mentions = self.mentions_of(&recorded_mention_ids(base));
        let row = Message {
            id: info.id.to_string(),
            chat: chat.clone(),
            sender,
            sender_name: if from_me {
                None
            } else {
                push_name.as_ref().map(ToString::to_string)
            },
            from_me,
            timestamp: info.timestamp.as_secs(),
            content,
            status: if from_me {
                Delivery::Sent
            } else {
                Delivery::None
            },
            delivered_at: None,
            read_at: None,
            quoted,
            reactions: Vec::new(),
            history_order: None,
            edited: false,
            mentions,
            forwarded: forwarded_of(base),
            thumbnail: thumbnail_of(base),
        };
        let is_poll = matches!(row.content, Content::Poll { .. });
        self.remember_poll(&row, message, &info.source.sender.to_non_ad_string(), None);
        // A new, normally delivered creation has no earlier votes to recover.
        // Offline delivery, PDO recovery and replay of an archived poll do not
        // establish that baseline: they may already have votes on the phone.
        let poll_baseline = is_poll
            && !info.is_offline
            && info.unavailable_request_id.is_none()
            && matches!(self.archive.message(&chat, &row.id), Ok(None));
        // A placeholder stored while the message could not be opened does
        // not count: this is the first time its content arrives.
        let sent_elsewhere = from_me
            && match self.archive.message(&chat, &row.id) {
                Ok(None) => true,
                Ok(Some(stored)) => stored.content.is_placeholder(),
                Err(_) => false,
            };
        let id = row.id.clone();
        self.archive_list_message(
            list,
            row,
            Some(message.encode_to_vec()),
            push_name.as_deref(),
            poll_baseline,
        );
        if sent_elsewhere {
            self.settle_early_receipts(&chat, &id);
        }
        if is_poll {
            self.pump_poll_votes();
        }
    }

    pub(super) fn alt_jid(&self, jid: &Jid) -> Option<Jid> {
        if jid.is_lid() {
            let pn = self.lid_to_pn.get(jid.user_base())?;
            format!("{pn}@s.whatsapp.net").parse().ok()
        } else {
            self.lid_to_pn.iter().find_map(|(lid, pn)| {
                (*pn == jid.user_base())
                    .then(|| format!("{lid}@lid").parse().ok())
                    .flatten()
            })
        }
    }

    /// Stores a placeholder for a message this device could not open, so
    /// it never vanishes without a trace. That includes our own messages
    /// sent from the phone: WhatsApp keeps some of them, such as live
    /// locations, off linked devices, and they belong in the chat all the same.
    pub(super) fn ingest_undecryptable(
        &mut self,
        info: &MessageInfo,
        unavailable: wa_events::UnavailableType,
        mode: wa_events::DecryptFailMode,
    ) {
        self.learn_source(&info.source);
        if unavailable == wa_events::UnavailableType::Bot {
            self.recover_wasa_roots_on_bot_failure();
        }
        // The sender marks internal traffic, such as reactions and protocol
        // messages, as not worth a placeholder.
        if info.source.chat.is_status_broadcast() || mode == wa_events::DecryptFailMode::Hide {
            return;
        }
        let from_me = info.source.is_from_me;
        let Some(chat) = self.message_chat(info) else {
            log::debug!("an unreadable broadcast-list message without its sender was not filed");
            return;
        };
        let edit_target = if info.source.chat.is_bot() && !from_me {
            info.bot_info
                .as_deref()
                .and_then(|bot| bot.edit_target_id.as_deref())
                .filter(|id| !id.is_empty())
        } else {
            None
        };
        let mut readable_edit_target = None;
        let row_id = match edit_target {
            Some(target) => match self.archive.message(&chat, target).ok().flatten() {
                // Keep one failure notice when failed edits target an
                // already-decrypted reply.
                Some(existing) if !matches!(existing.content, Content::PhoneOnly { .. }) => {
                    readable_edit_target = Some(target);
                    self.bot_edit_placeholders
                        .get(&(chat.clone(), target.to_owned()))
                        .filter(|notice_id| {
                            self.archive
                                .message(&chat, notice_id.as_str())
                                .ok()
                                .flatten()
                                .is_some_and(|row| matches!(row.content, Content::PhoneOnly { .. }))
                        })
                        .cloned()
                        .unwrap_or_else(|| info.id.to_string())
                }
                _ => target.to_owned(),
            },
            None => info.id.to_string(),
        };
        if row_id.as_str() != info.id.as_str() {
            self.record_edit_id(&chat, &info.id, &row_id);
            if let Some(played) = self.early.take_read(&chat, &info.id) {
                if self
                    .archive
                    .message(&chat, &row_id)
                    .ok()
                    .flatten()
                    .is_some_and(|message| !message.from_me)
                {
                    let _ = self.archive.mark_read_to(&chat, &row_id);
                    if played {
                        self.store_played(&chat, &row_id);
                    }
                    self.emit_chat(&chat);
                } else {
                    self.early.wait_read(&chat, &row_id, played);
                }
            }
        } else if let Err(error) = self.archive.remove_edit_id(&chat, &info.id) {
            log::warn!("could not clear stale edit id alias: {error}");
        }
        if let Some(existing) = self.archive.message(&chat, &row_id).ok().flatten() {
            if let Some(target) = readable_edit_target
                && matches!(existing.content, Content::PhoneOnly { .. })
            {
                self.bot_edit_placeholders
                    .insert((chat, target.to_owned()), row_id);
            }
            return;
        }
        let push_name = (!info.push_name.is_empty()).then(|| info.push_name.clone());
        let list = received_through_list(&info.source);
        let sender = if from_me {
            self.me()
        } else if list.is_some() {
            // The person whose chat it is, as in `ingest`.
            chat.clone()
        } else {
            self.canonical(&info.source.sender)
        };
        let live_location = info.media_type == Some(EncMediaType::LiveLocation);
        if live_location && self.absorb_masked_live_location(&chat, &sender, &row_id, info) {
            return;
        }
        let row = Message {
            id: row_id,
            chat,
            sender,
            sender_name: if from_me {
                None
            } else {
                push_name.as_ref().map(ToString::to_string)
            },
            from_me,
            timestamp: info.timestamp.as_secs(),
            content: match unavailable {
                // A live location keeps moving on the phone only, so say
                // where to follow it rather than that it is on its way.
                _ if live_location => Content::PhoneOnly {
                    view_once: false,
                    live_location: true,
                    once: None,
                },
                // The phone never shares these with linked devices, so do not
                // suggest that the message is still on its way.
                wa_events::UnavailableType::ViewOnce => Content::PhoneOnly {
                    view_once: true,
                    live_location: false,
                    once: None,
                },
                wa_events::UnavailableType::Hosted | wa_events::UnavailableType::Bot => {
                    Content::PhoneOnly {
                        view_once: false,
                        live_location: false,
                        once: None,
                    }
                }
                _ => Content::Unsupported {
                    what: "Waiting for this message. Open WhatsApp on your phone".to_owned(),
                },
            },
            status: if from_me {
                Delivery::Sent
            } else {
                Delivery::None
            },
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            history_order: None,
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        };
        let id = row.id.clone();
        let chat = row.chat.clone();
        self.archive_list_message(list, row, None, push_name.as_deref(), false);
        if let Some(target) = readable_edit_target
            && self
                .archive
                .message(&chat, &id)
                .ok()
                .flatten()
                .is_some_and(|stored| matches!(stored.content, Content::PhoneOnly { .. }))
        {
            self.bot_edit_placeholders
                .insert((chat.clone(), target.to_owned()), id.clone());
        }
        if from_me {
            self.settle_early_receipts(&chat, &id);
        }
    }

    /// Archives a message and emits chat and row updates.
    /// Returns whether the row was stored.
    pub(super) fn store_message(
        &mut self,
        message: Message,
        raw: Option<Vec<u8>>,
        push_name: Option<&str>,
    ) -> bool {
        self.archive_message(message, raw, push_name, false)
    }

    /// The phone's "Keep chats archived" once it has said, else Settings'.
    /// A stored setting that could not be read is read again here, and
    /// keeps chats archived while it stays unreadable.
    pub(super) fn keeps_chats_archived(&mut self) -> bool {
        if self.unarchive.phone_unread {
            match self.archive.unarchive_chats() {
                Ok(setting) => {
                    self.unarchive.phone = setting;
                    self.unarchive.phone_unread = false;
                }
                Err(_) => return true,
            }
        }
        self.unarchive
            .phone
            .map_or(self.unarchive.keep_archived, |unarchive| !unarchive)
    }

    /// Stores `message`; `poll_baseline` records a live poll creation's
    /// zero-vote baseline once the row is archived, before the interface
    /// hears of it. A skipped or failed insert leaves no baseline behind.
    pub(super) fn archive_message(
        &mut self,
        message: Message,
        raw: Option<Vec<u8>>,
        push_name: Option<&str>,
        poll_baseline: bool,
    ) -> bool {
        if self.removed_from_chat(&message.chat, &message.id, message.timestamp) {
            return false;
        }
        let chat = message.chat.clone();
        self.ensure_chat(&chat, if message.from_me { None } else { push_name });
        if let Some(push_name) = push_name
            && !message.from_me
        {
            let sender = message.sender.clone();
            self.remember_push_name(&sender, push_name);
        }
        let existing = self.archive.message(&chat, &message.id).ok().flatten();
        // A repeated original must not undo a later deletion for everyone.
        if existing
            .as_ref()
            .is_some_and(|existing| matches!(existing.content, Content::Revoked))
        {
            return false;
        }
        let is_new = existing.is_none();
        let mut message = message;
        // A duplicate delivery or a history replay reclassifies the same
        // message. Carry what the row already knew about its files over, or
        // the insert below replaces the content with a fresh classification
        // that has no downloaded path.
        if let Some(existing) = &existing {
            message.content.keep_local_paths(&existing.content);
            keep_live_location_notice(&mut message.content, existing);
            // Nor a later edit, as with a history replay.
            if existing.edited && !message.edited {
                let original = std::mem::replace(&mut message.content, existing.content.clone());
                message.content.keep_attachment_details(&original);
                message.edited = true;
                message.quoted = existing.quoted.clone();
                message.mentions = existing.mentions.clone();
                message.thumbnail = existing.thumbnail.clone();
            }
        }
        if let Err(error) = self
            .archive
            .insert_with_call_log_state(&message, raw.as_deref(), false)
        {
            log::warn!("could not store a message: {error}");
            return false;
        }
        // Only a stored message can be moved to the server's time.
        if message.from_me && message.status == Delivery::Pending {
            self.awaiting_ack.insert(
                message.id.clone(),
                AwaitingAck::Message(message.chat.clone()),
            );
        }
        self.retire_local_call_twins(&message);
        if existing
            .as_ref()
            .is_none_or(|existing| existing.content != message.content)
        {
            self.media_changed(
                &chat,
                existing.as_ref().map(|existing| &existing.content),
                Some(&message.content),
            );
        }
        if poll_baseline && let Err(error) = self.archive.mark_poll_history(&chat, &message.id) {
            log::warn!("could not store a live poll baseline: {error}");
        }
        // History is filed elsewhere, so this is a live message, ours or
        // theirs. A duplicate delivery or one older than the archiving does
        // not bring the chat back.
        if is_new
            && !self.keeps_chats_archived()
            && let Err(error) = self
                .archive
                .unarchive_for_message(&chat, message.timestamp.saturating_mul(1000))
        {
            log::warn!("could not unarchive a chat: {error}");
        }
        // The phone may have read it, and reacted, before it reached us.
        let read_on_phone = self.settle_early_events(&chat, &message.id);
        let unread = is_new
            && !message.from_me
            && !read_on_phone
            && self
                .archive
                .read_through(&chat)
                .ok()
                .flatten()
                // A new live message may share the read message's second. Its
                // distinct id already passed the duplicate check above.
                .is_none_or(|through| message.timestamp >= through);
        if unread {
            let _ = self.archive.bump_unread(&chat);
        } else if message.from_me
            && matches!(
                message.status,
                Delivery::Sent | Delivery::Delivered | Delivery::Read | Delivery::Played
            )
        {
            // A reply sent from the phone/another companion reads the preceding
            // conversation there. Replayed replies cannot clear newer arrivals.
            let _ = self.archive.mark_read_to(&chat, &message.id);
        }
        let mut stored = self
            .archive
            .message(&chat, &message.id)
            .ok()
            .flatten()
            .unwrap_or(message);
        self.polish(&mut stored);
        // Every live incoming message reaches the interface, read or not, so
        // its sender's typing state ends; only an unread one outside the
        // history's quiet window notifies. A message delayed in that window
        // still ends the dots.
        let notify = unread && !self.syncing;
        let incoming = (is_new && !stored.from_me).then(|| stored.clone());
        self.emit(Event::Messages {
            chat: chat.clone(),
            messages: vec![stored],
            older: false,
            complete: false,
        });
        // The queue is a snapshot of the chat list. A chat outside it that has
        // just become active has to be able to join, or the ten most recently
        // active chats stay the ones that were active when it was read.
        if !self.prefetch.holds(&chat) {
            self.prefetch.touch();
        }
        self.emit_chat(&chat);
        if let Some(message) = incoming {
            self.emit(Event::Incoming {
                chat,
                message: Box::new(message),
                notify,
            });
        }
        true
    }
}
