//! Handles events from the protocol library.

use super::*;

impl Worker {
    // --- WhatsApp events -------------------------------------------------

    /// The callback owns its original generation, even if it runs after logout.
    pub(super) async fn handle_session_deletion(
        &mut self,
        generation: u64,
        event: Arc<wa_events::Event>,
    ) {
        if generation == self.privacy.generation {
            self.handle_wa_event(event).await;
        }
    }

    /// Takes an event only from the connection that is still this account's.
    /// A callback from a stopped connection can be queued while the account
    /// unlinks; settling it afterwards would file its chats, notices or
    /// receipts into the archive of the account that replaced it.
    pub(super) async fn whatsapp_event(&mut self, session: u64, event: Arc<wa_events::Event>) {
        if session == self.account_session {
            self.handle_wa_event(event).await;
        }
    }

    pub(super) async fn handle_wa_event(&mut self, event: Arc<wa_events::Event>) {
        use wa_events::Event as E;
        match &*event {
            // Call signaling. An `<offer>` that should ring, and the `accept`/`reject`/`terminate`
            // that decide the call this worker already owns: the peer's answer is the only thing
            // that moves a call out of dialing, never the fact that dialing started.
            E::IncomingCall(call) => self.call_signaling(call).await,
            E::MissedCall(call) => {
                // A call that rang here is filed as it ends, under its own chat (a group call's
                // under its group); the notice is filed only for a call this device never rang.
                if !self.call_resolved(&call.call_id, None) {
                    self.missed_call_entry(call);
                }
            }
            E::CallLogSync(sync) => self.call_log_entry(
                &sync.call_id,
                Some(&sync.call_creator_jid),
                Some(sync.from_me),
                &sync.record,
                false,
            ),
            E::CallLogHistory(history) => {
                if let Some(call_id) = history.record.call_id.clone() {
                    self.call_log_entry(
                        &call_id,
                        history.call_creator_jid.as_ref(),
                        history.from_me,
                        &history.record,
                        true,
                    );
                }
            }
            E::CallEndedElsewhere(call) => {
                self.call_resolved(
                    &call.call_id,
                    Some(match call.outcome {
                        whatsapp_rust::types::call::ElsewhereOutcome::Rejected => {
                            crate::calls::CallOutcome::DeclinedElsewhere
                        }
                        _ => crate::calls::CallOutcome::AnsweredElsewhere,
                    }),
                );
            }
            E::PairingQrCode(qr) => {
                // The prefix lets the phone camera open WhatsApp at Linked devices.
                self.pairing.qr = Some(format!("{NATIVE_CAMERA_DEEP_LINK_PREFIX}{}", qr.code));
                let status = self.unlinked();
                self.set_status(status);
            }
            E::PairingCode(code) => {
                self.pairing.code = Some(code.code.clone());
                let status = self.unlinked();
                self.set_status(status);
            }
            E::PairingCodeError(error) => {
                self.pairing.code = None;
                self.pairing.phone = None;
                self.emit(Event::Error(
                    crate::i18n::gettext(self.locale, "Could not link by phone number: {}")
                        .replacen("{}", &error.error.to_string(), 1),
                ));
                let status = self.unlinked();
                self.set_status(status);
                // A failed phone-number request can be the last thing that
                // connection does: its QR refs may already be spent, which
                // leaves nothing to show and no code to scan. A fresh client
                // brings the QR screen back instead of an empty spinner.
                if self.pairing.qr.is_none() {
                    let _ = self.commands.send(Command::Relink);
                }
            }
            E::PairingQrCodesExhausted(exhausted) => {
                self.pairing.qr = None;
                let status = self.unlinked();
                self.set_status(status);
                // WhatsApp answers six QR refs and then ends the connection.
                // A QR-only link is shut down for good at that point, and a
                // shut-down client refuses to connect again, so reconnecting
                // it left the linking screen on "Waiting for a code from
                // WhatsApp…" forever. Only a new client over the same device
                // store asks for a fresh set of refs.
                if exhausted.disconnected {
                    let _ = self.commands.send(Command::Relink);
                }
            }
            E::PairSuccess(pair) => {
                self.pairing.qr = None;
                self.pairing.code = None;
                self.pairing.phone = None;
                self.remember_identity(Some(pair.id.clone()), Some(pair.lid.clone()), None);
                self.set_status(LinkStatus::Connecting);
            }
            E::Connected(_) => {
                let (pn, lid, name) = match &self.client {
                    Some(client) => (client.pn(), client.lid(), Some(client.push_name())),
                    None => (None, None, None),
                };
                self.remember_identity(pn, lid, name);
                self.drop_own_chat_calls();
                self.set_status(LinkStatus::Connected);
                self.fetch_blocklist();
                self.retry_message_removals();
                self.refresh_communities();
                // A new connection may reach a phone that was away before.
                self.older.warned.clear();
                self.refresh_legacy_preferences();
                self.retry_avatars();
                self.pump_read_sync();
                self.pump_favorite_chats();
                self.poll_history.reconnect(Instant::now());
                self.push_favorites();
                self.fetch_missing_favorites();
                self.recover_favorites();
                self.recover_first_names();
                self.ask_bot_names();
                self.recover_stars();
                self.wasa.bot_failure_resynced = false;
                self.recover_wasa_roots();
                self.recover_link_previews();
                let _ = self.archive.retry_poll_votes();
                self.pump_poll_votes();
                if let Some(client) = self.client.clone() {
                    let me = self.own.pn.clone().and_then(|pn| Self::jid_of(&pn));
                    let commands = self.commands.clone();
                    let session = self.account_session;
                    self.presence.generation = self.presence.generation.wrapping_add(1);
                    self.presence.sent = None;
                    self.presence.in_flight = false;
                    self.presence.refresh_pending = false;
                    self.announce_presence(self.presence.wanted);
                    for chat in std::mem::take(&mut self.presence.waiting) {
                        self.subscribe_presence(chat);
                    }
                    spawn_pin_limit_check(client.clone(), self.events.clone(), self.waker.clone());
                    spawn_calling_gate_log(client.clone());
                    let channels = self.commands.clone();
                    let followed = client.clone();
                    self.channel_list_generation = self.channel_list_generation.wrapping_add(1);
                    let generation = self.channel_list_generation;
                    tokio::spawn(async move {
                        // A channel's Mute lives on the channel, not in the
                        // chat's app state, so read it from the server.
                        match followed.newsletter().list_subscribed().await {
                            Ok(list) => {
                                let pictures = list
                                    .iter()
                                    .map(|channel| {
                                        (
                                            channel.jid.to_string(),
                                            super::super::ChannelPicture::of(channel),
                                        )
                                    })
                                    .collect();
                                // History sync often carries no channel name,
                                // which leaves only the bare id to show. Every
                                // id goes, named or not: the list is also what
                                // tells a followed channel from a stale one.
                                let names = list
                                    .iter()
                                    .map(|channel| (channel.jid.to_string(), channel.name.clone()))
                                    .collect();
                                let mutes = list
                                    .into_iter()
                                    .filter_map(|channel| {
                                        Some((channel.jid.to_string(), channel.muted?))
                                    })
                                    .collect();
                                let _ = channels.send(Command::ChannelNames { generation, names });
                                let _ = channels.send(Command::ChannelMutes(mutes));
                                let _ = channels.send(Command::ChannelPictures(Some(pictures)));
                            }
                            Err(error) => {
                                log::debug!("followed channels not listed: {error}");
                                let _ = channels.send(Command::ChannelPictures(None));
                            }
                        }
                    });
                    tokio::spawn(async move {
                        publish_account_privacy(&client, &commands).await;
                        if let Some(me) = me {
                            match client
                                .contacts()
                                .get_user_info(std::slice::from_ref(&me))
                                .await
                            {
                                Ok(info) => {
                                    let about = info
                                        .get(&me)
                                        .and_then(|info| info.status.clone())
                                        .filter(|about| !about.is_empty());
                                    let _ = commands.send(Command::MeInfo { session, about });
                                }
                                Err(error) => log::debug!("own info not fetched: {error}"),
                            }
                        }
                    });
                }
            }
            E::Disconnected(disconnected) => {
                if matches!(self.status, LinkStatus::Connected | LinkStatus::Connecting) {
                    self.set_status(LinkStatus::Disconnected {
                        reason: disconnected.reason.to_string(),
                    });
                }
            }
            E::LoggedOut(_) => self.on_logged_out().await,
            E::ConnectFailure(failure) => {
                if !failure.reason.is_logged_out() {
                    let detail = failure
                        .message
                        .as_ref()
                        .map(|message| format!(": {message}"))
                        .unwrap_or_default();
                    self.emit(Event::ConnectionError(crate::i18n::fill(
                        &crate::i18n::gettext(
                            self.locale,
                            "WhatsApp connection failed ({:?}){detail}",
                        ),
                        &[
                            (":?", &format!("{:?}", failure.reason)),
                            ("detail", detail.as_str()),
                        ],
                    )));
                }
            }
            E::StreamReplaced(_) => {
                self.emit(Event::ConnectionError(
                    crate::i18n::gettext(
                        self.locale,
                        "Another WhatsApp Web session replaced this one",
                    )
                    .into_owned(),
                ));
            }
            E::TemporaryBan(ban) => {
                self.set_status(LinkStatus::Failed(
                    crate::i18n::gettext(
                        self.locale,
                        "WhatsApp has temporarily blocked this account ({:?})",
                    )
                    .replacen("{:?}", &format!("{:?}", ban.code), 1),
                ));
            }
            E::ClientOutdated(_) => {
                self.set_status(LinkStatus::Failed(
                    crate::i18n::gettext(
                        self.locale,
                        "WhatsApp rejected this version of CosmicZap. Update the app",
                    )
                    .into_owned(),
                ));
            }
            E::Messages(batch) => {
                for inbound in batch.messages.iter() {
                    self.resolve_lid_chat(&inbound.info.source.chat).await;
                    self.ingest(&inbound.message, &inbound.info);
                }
            }
            E::UndecryptableMessage(undecryptable) => {
                self.resolve_lid_chat(&undecryptable.info.source.chat).await;
                self.ingest_undecryptable(
                    &undecryptable.info,
                    undecryptable.unavailable_type,
                    undecryptable.decrypt_fail_mode,
                );
            }
            E::Receipt(receipt) => self.on_receipt(receipt),
            E::ChatPresence(presence) => {
                self.learn_source(&presence.source);
                // Match WhatsApp: only other participants appear as typing,
                // including when our presence arrives from a linked device.
                if self.is_me(&self.canonical(&presence.source.sender)) {
                    return;
                }
                self.emit(Event::Typing {
                    chat: self.canonical(&presence.source.chat),
                    sender: self.canonical(&presence.source.sender),
                    activity: match presence.state {
                        ChatActivity::Typing => Some(crate::model::ChatActivity::Typing),
                        ChatActivity::RecordingAudio => {
                            Some(crate::model::ChatActivity::RecordingAudio)
                        }
                        _ => None,
                    },
                });
            }
            E::Presence(presence) => {
                // The answer names the contact as the request did, by privacy
                // id, whose number only the library may know yet.
                let id = self.canonical_sync_chat(&presence.from).await;
                self.emit(Event::Presence {
                    id,
                    online: presence.status != PresenceStatus::Unavailable,
                    last_seen: presence.last_seen.map(|when| when.as_secs()),
                });
            }
            E::ContactUpdate(update) => self.on_contact_update(update),
            E::ContactRemoved(removed) => self.on_contact_removed(&removed.jid),
            E::GroupUpdate(update) => {
                let chat = self.canonical(&update.group_jid);
                use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
                // A group made on the phone can announce itself before any
                // message arrives; without a row the metadata has nowhere to land.
                // The row is dated by the notice, or it would sort last.
                if matches!(&*update.action, GroupNotificationAction::Create { .. })
                    && !self.predates_removal(&chat, update.timestamp.as_secs())
                {
                    self.ensure_chat(&chat, None);
                    let _ = self
                        .archive
                        .touch_activity(&chat, update.timestamp.as_secs());
                    self.emit_chat(&chat);
                }
                if let GroupNotificationAction::Description { description, .. } = &*update.action {
                    *self
                        .group_info
                        .description_generation
                        .entry(chat.clone())
                        .or_default() += 1;
                    self.ensure_chat(&chat, None);
                    if self
                        .archive
                        .set_group_description(&chat, description.as_deref().unwrap_or_default())
                        .is_ok()
                    {
                        self.emit_chat(&chat);
                    }
                }
                if let GroupNotificationAction::Ephemeral { expiration, .. } = &*update.action {
                    let timestamp = update.timestamp.as_secs();
                    // Message removal does not order a timer setting, so a
                    // newer setting that predates a clear still applies. Only
                    // a chat removed outright is not brought back by one.
                    let deleted = self.archive.chat(&chat).ok().flatten().is_none()
                        && self.predates_removal(&chat, timestamp);
                    if !deleted {
                        self.ensure_chat(&chat, None);
                        let accepted = self
                            .archive
                            .set_ephemeral(&chat, *expiration, timestamp)
                            .unwrap_or(false);
                        log::debug!(
                            target: "cosmiczap_backend::disappearing",
                            "group timer update: duration={expiration}s timestamp={timestamp} accepted={accepted}"
                        );
                        if accepted {
                            // The actor may arrive as a LID or a phone number.
                            // With neither, the notice names nobody rather than
                            // claiming we made a change we did not.
                            // A notice may name the actor only by a privacy
                            // id. The notification carries the phone number
                            // beside it, so learn the pair and name the
                            // contact rather than "Unknown".
                            if let (Some(lid), Some(pn)) =
                                (&update.participant, &update.participant_pn)
                            {
                                self.learn_pair(lid, pn);
                            }
                            let raw_actor = update
                                .participant_pn
                                .as_ref()
                                .or(update.participant.as_ref());
                            let actor =
                                raw_actor.map(|jid| self.canonical(jid)).unwrap_or_default();
                            let from_me = !actor.is_empty() && actor == self.me();
                            // Two notifications without an id must not share a
                            // key: the fallback carries the timestamp, action,
                            // actor and duration that tell them apart. The key
                            // uses the server's own actor id, not the resolved
                            // name, so learning a privacy-id mapping cannot
                            // change it and duplicate the notice on redelivery.
                            let key_actor = raw_actor
                                .map(|jid| jid.to_string())
                                .unwrap_or_else(|| "unknown".to_owned());
                            let id = match update.notification_id.as_deref() {
                                Some(notification) => format!(
                                    "{}{}-{}",
                                    crate::model::TIMER_NOTICE_PREFIX,
                                    notification,
                                    update.action_index
                                ),
                                None => format!(
                                    "{}{}-{}-{}-{}",
                                    crate::model::TIMER_NOTICE_PREFIX,
                                    timestamp,
                                    update.action_index,
                                    key_actor,
                                    expiration
                                ),
                            };
                            self.file_timer_notice(
                                &chat,
                                &id,
                                actor,
                                from_me,
                                timestamp,
                                *expiration,
                                update.notify.as_deref(),
                            );
                            self.emit_chat(&chat);
                        }
                    }
                }
                // Who may edit the group's info changes at once; the refresh
                // below confirms it along with everything else.
                let locked = match &*update.action {
                    GroupNotificationAction::Locked { .. } => Some(true),
                    GroupNotificationAction::Unlocked => Some(false),
                    _ => None,
                };
                if let Some(locked) = locked
                    && self.archive.set_info_locked(&chat, locked).is_ok()
                {
                    self.emit_chat(&chat);
                }
                // An admin removing us is a leave, as our own is: the notice
                // names us, and nothing else marks the group left.
                if let GroupNotificationAction::Remove { participants, .. } = &*update.action
                    && participants.iter().any(|participant| {
                        [
                            Some(&participant.jid),
                            participant.phone_number.as_ref(),
                            participant.lid.as_ref(),
                        ]
                        .into_iter()
                        .flatten()
                        .any(|jid| self.is_me(&self.canonical(jid)))
                    })
                {
                    self.finish_leave(&chat, false);
                }
                self.request_group_info(&chat, true);
            }
            E::ArchiveUpdate(update) => {
                let chat = self.canonical(&update.jid);
                // The update can arrive before history creates the chat.
                self.ensure_chat(&chat, None);
                let _ = self.archive.set_archived_at(
                    &chat,
                    update.action.archived.unwrap_or(false),
                    update.timestamp.as_millis(),
                );
                self.emit_chat(&chat);
            }
            E::PinUpdate(update) => {
                let chat = self.canonical(&update.jid);
                self.ensure_chat(&chat, None);
                let _ = self.archive.set_pinned_at(
                    &chat,
                    update.action.pinned.unwrap_or(false),
                    update.timestamp.as_millis(),
                );
                self.emit_chat(&chat);
            }
            E::MuteUpdate(update) => {
                let chat = self.canonical(&update.jid);
                // App state keeps mutes of channels long unfollowed, and a
                // channel's own Mute comes from the server's list instead.
                // Such a mute must not file an empty "Unknown" channel.
                if chat.ends_with("@newsletter") && matches!(self.archive.chat(&chat), Ok(None)) {
                    return;
                }
                self.ensure_chat(&chat, None);
                let until = if update.action.muted.unwrap_or(false) {
                    Some(seconds(update.action.mute_end_timestamp.unwrap_or(0)))
                } else {
                    None
                };
                let _ = self
                    .archive
                    .set_muted_at(&chat, until, update.timestamp.as_millis());
                self.emit_chat(&chat);
            }
            E::RemoveRecentStickerUpdate(update) => self.recent_sticker_removed(update),
            E::FavoriteStickerUpdate(update) => self.favorite_sticker_update(update),
            E::FavoritesUpdate(update) => self.favorite_chats_update(update),
            E::StarUpdate(update) => self.star_update(update),
            E::LockChatUpdate(update) => {
                let chat = self.canonical(&update.jid);
                self.ensure_chat(&chat, None);
                let locked = update.action.locked.unwrap_or(false);
                let _ = self
                    .archive
                    .set_locked_at(&chat, locked, update.timestamp.as_millis());
                self.emit_chat(&chat);
            }
            E::DeleteChatUpdate(update) => {
                log::info!("chat removal: received delete update");
                let chat = self.canonical_sync_chat(&update.jid).await;
                let through = removal_point(
                    update
                        .action
                        .message_range
                        .as_option()
                        .and_then(|range| range.last_message_timestamp),
                    update.timestamp.as_secs(),
                );
                self.remove_chat(&chat, through, update.delete_media);
            }
            E::ClearChatUpdate(update) => {
                log::info!("chat removal: received clear update");
                let chat = self.canonical_sync_chat(&update.jid).await;
                let through = removal_point(
                    update
                        .action
                        .message_range
                        .as_option()
                        .and_then(|range| range.last_message_timestamp),
                    update.timestamp.as_secs(),
                );
                let _ = self.empty_chat(&chat, through, update.delete_media, update.delete_starred);
            }
            E::DeleteMessageForMeUpdate(update) => {
                self.canonical_sync_chat(&update.chat_jid).await;
                let outcome =
                    self.delete_message_here(&update.chat_jid.to_string(), &update.message_id);
                // One line per deletion, with no ids, numbers or contents:
                // enough to tell one that named no copy here from one that
                // never arrived, whichever account it came to.
                log::info!(
                    "message removal: phone deleted a message for me, from_me={} full_sync={} here={outcome:?}",
                    update.from_me,
                    update.sync_origin.is_full_sync()
                );
            }
            E::MarkChatAsReadUpdate(update) => {
                let chat = self.canonical(&update.jid);
                self.ensure_chat(&chat, None);
                if update.action.read.unwrap_or(true) {
                    let through = update
                        .action
                        .message_range
                        .as_option()
                        .and_then(|range| range.last_message_timestamp);
                    if let Some(through) = through {
                        let _ = self.archive.mark_read_through(&chat, seconds(through));
                    } else {
                        let _ = self.archive.mark_read(&chat);
                    }
                    let _ = self.archive.set_marked_unread(&chat, false);
                } else {
                    // Marked unread on another device: the empty dot, as the
                    // phone shows it, with any real count kept.
                    let _ = self.archive.finish_read_sync(&chat, i64::MAX);
                    let _ = self.archive.set_marked_unread(&chat, true);
                }
                self.emit_chat(&chat);
            }
            E::HistorySync(lazy) => self.on_history_sync(lazy).await,
            E::DisappearingModeChanged(update) => {
                // This is a contact's default for new conversations, not a
                // timer change in an existing chat. Per-chat changes arrive
                // as EPHEMERAL_SETTING or a typed group Ephemeral action.
                let id = self.canonical(&update.from);
                let timestamp = update.setting_timestamp.as_secs();
                if self.is_me(&id) {
                    let stored = self
                        .archive
                        .meta("default_ephemeral_setting_timestamp")
                        .ok()
                        .flatten()
                        .and_then(|value| value.parse::<i64>().ok())
                        .unwrap_or_default();
                    if timestamp >= stored {
                        let _ = self
                            .archive
                            .set_meta("default_ephemeral_expiration", &update.duration.to_string());
                        let _ = self.archive.set_meta(
                            "default_ephemeral_setting_timestamp",
                            &timestamp.to_string(),
                        );
                    }
                }
            }
            E::PictureUpdate(update) => {
                let id = self.canonical(&update.jid);
                self.refresh_avatar(id, update.removed);
            }
            E::UserAboutUpdate(update) if self.is_me(&self.canonical(&update.jid)) => {
                let _ = self.archive.set_meta("me_about", &update.status);
                self.own.about = Some(update.status.clone()).filter(|about| !about.is_empty());
                self.emit(self.me_event());
            }
            E::UnarchiveChatsSettingUpdate(update) => {
                match self
                    .archive
                    .set_unarchive_chats_at(update.unarchive_chats, update.timestamp.as_millis())
                {
                    Ok(unarchive) => {
                        self.unarchive.phone = Some(unarchive);
                        self.unarchive.phone_unread = false;
                    }
                    Err(error) => {
                        log::warn!("could not store the phone's archive setting: {error}")
                    }
                }
            }
            E::DisableLinkPreviewsUpdate(update) => {
                // The phone has spoken, stored or not, so the end of a
                // snapshot must not take its silence for the default.
                self.link_previews.unknown = false;
                match self.archive.set_link_previews_disabled_at(
                    update.previews_disabled,
                    update.timestamp.as_millis(),
                ) {
                    Ok(disabled) => {
                        self.link_previews.disabled = disabled;
                        self.emit(Event::LinkPreviewsDisabled(disabled));
                    }
                    Err(error) => {
                        log::warn!("could not store the phone's link preview setting: {error}")
                    }
                }
            }
            E::SelfPushNameUpdated(update) => {
                self.own.name = Some(update.new_name.clone());
                let _ = self.archive.set_meta("me_name", &update.new_name);
                self.emit(self.me_event());
                self.push_name_synced();
            }
            E::OfflineSyncCompleted(_) => self.emit_chats(),
            E::ServerAck(ack) => self.server_ack(ack),
            _ => {}
        }
    }
}
