//! Files history sync chunks in the archive.

use super::*;

impl Worker {
    // --- history ---------------------------------------------------------

    pub(super) async fn on_history_sync(&mut self, lazy: &wa_events::LazyHistorySync) {
        // The id of the request an on-demand chunk answers.
        let session = lazy.peer_data_request_session_id().map(str::to_owned);
        let on_demand =
            lazy.sync_type() == ON_DEMAND || lazy.peer_data_request_session_id().is_some();
        // Background chunks are filed like any other but leave the banner, and
        // a history sync already running, as they were.
        let history = !on_demand && loads_chat_history(lazy.sync_type());
        if history {
            self.sync_deadline = Some(Instant::now() + SYNC_QUIET);
            self.set_syncing(true);
            if let Some(progress) = lazy.progress() {
                self.emit(Event::SyncProgress(progress.min(100)));
            }
        }
        let compressed = lazy.compressed_bytes().clone();
        let parsed = tokio::task::spawn_blocking(move || parse_history(&compressed)).await;
        match parsed {
            Ok(Ok(parsed)) => {
                let (standalone, metadata, add_ons, parsed_pins) = parsed.chats.iter().fold(
                    (0, 0, 0, 0),
                    |(standalone, metadata, add_ons, pins), chat| {
                        (
                            standalone + chat.diagnostics.standalone_pins,
                            metadata + chat.diagnostics.pin_metadata,
                            add_ons + chat.diagnostics.pin_add_ons,
                            pins + chat.pins.len(),
                        )
                    },
                );
                if history || standalone + metadata + add_ons > 0 {
                    log::info!(
                        "history pins: standalone={standalone}, metadata={metadata}, add_ons={add_ons}, parsed={parsed_pins}"
                    );
                }
                if on_demand {
                    log::info!(
                        "poll recovery: on-demand history received; chats={}, messages={}, standalone_votes={}",
                        parsed.chats.len(),
                        parsed
                            .chats
                            .iter()
                            .map(|chat| chat.messages.len())
                            .sum::<usize>(),
                        parsed
                            .chats
                            .iter()
                            .map(|chat| chat.poll_updates.len())
                            .sum::<usize>()
                    );
                    for chat in &parsed.chats {
                        log::info!(
                            "history reload: parsed entries={}, visible={}, reactions={}, votes={}, counts={:?}",
                            chat.diagnostics.entries,
                            chat.messages.len(),
                            chat.reactions.len(),
                            chat.poll_updates.len(),
                            chat.diagnostics,
                        );
                    }
                }
                let filed = self.apply_history(parsed, !on_demand);
                if on_demand {
                    self.answer_older(filed, session.as_deref());
                }
            }
            Ok(Err(error)) => {
                log::warn!("a history chunk could not be read");
                self.emit(Event::Error(
                    crate::i18n::gettext(
                        self.locale,
                        "Could not read part of the chat history: {error}",
                    )
                    .replace("{error}", &error.to_string()),
                ));
            }
            Err(_error) => log::warn!("history parsing worker failed"),
        }
        if history && lazy.progress().is_some_and(|progress| progress >= 100) {
            self.sync_deadline = Some(Instant::now() + Duration::from_secs(3));
        }
        self.emit_chats();
    }

    /// Archives a history chunk. `metadata` controls chat-state updates.
    /// Returns each chat's message count and whether the phone has more.
    ///
    /// The chunk commits once. Committed statement by statement, a first
    /// sync rewrote and re-encrypted the same chat, index and table pages
    /// for every message it filed, and wrote many times the archive's size
    /// (#839). A write that fails still rolls back alone.
    pub(super) fn apply_history(
        &mut self,
        parsed: ParsedHistory,
        metadata: bool,
    ) -> Vec<(ChatId, usize, Option<bool>)> {
        self.in_one_commit(|worker| worker.file_history(parsed, metadata))
    }

    /// Runs `work` with its archive writes committed together at the end.
    pub(super) fn in_one_commit<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let batched = self.open_batch();
        let result = work(self);
        self.close_batch(batched);
        result
    }

    /// Starts archive writes that commit together at `close_batch`. Should
    /// the batch not open, each write commits on its own as before.
    pub(super) fn open_batch(&self) -> bool {
        match self.archive.begin_batch() {
            Ok(()) => true,
            Err(error) => {
                log::warn!("archive writes not batched: {error}");
                false
            }
        }
    }

    pub(super) fn close_batch(&self, batched: bool) {
        if !batched {
            return;
        }
        let drops = std::mem::take(
            &mut *self
                .cache_drops_after_commit
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        match self.archive.end_batch() {
            Ok(()) => self.drop_cached_media(&drops),
            Err(error) => {
                log::warn!("could not commit a batch of archive writes: {error}");
            }
        }
    }

    pub(super) fn file_history(
        &mut self,
        parsed: ParsedHistory,
        metadata: bool,
    ) -> Vec<(ChatId, usize, Option<bool>)> {
        // Chats whose listed pictures, documents or links changed, told
        // once each rather than once per imported message.
        let mut media_changed_in: HashSet<ChatId> = HashSet::new();
        for (lid, pn) in &parsed.lids {
            if let (Some(lid), Some(pn)) = (Self::jid_of(lid), Self::jid_of(pn)) {
                self.learn_pair(&lid, &pn);
            }
        }
        if !parsed.stickers.is_empty() {
            log::info!(
                "the phone listed {} recently used stickers",
                parsed.stickers.len()
            );
        }
        for sticker in &parsed.stickers {
            let Some(hash) = sticker_hash(
                sticker.file_sha256.as_deref(),
                sticker.file_enc_sha256.as_deref(),
            ) else {
                continue;
            };
            if let Err(_error) = self.archive.upsert_phone_sticker(
                &hash,
                &sticker.encode_to_vec(),
                seconds(sticker.last_sticker_sent_ts.unwrap_or(0)),
                sticker.weight.unwrap_or(0.0),
            ) {
                log::warn!("could not store a sticker");
            }
        }
        for chat in &parsed.chats {
            if let (Some(lid), Some(pn)) = (&chat.lid_jid, &chat.pn_jid)
                && let (Some(lid), Some(pn)) = (Self::jid_of(lid), Self::jid_of(pn))
            {
                self.learn_pair(&lid, &pn);
            }
        }
        let mut filed = Vec::new();
        for (id, name) in &parsed.push_names {
            let id = self.canonical_str(id);
            self.remember_push_name(&id, name);
        }
        for mut chat in parsed.chats {
            let id = self.canonical_str(&chat.id);
            if id.ends_with("@broadcast") {
                continue;
            }
            let existing = self.archive.chat(&id).ok().flatten();
            if let Some(through) = self.archive.removal_point(&id).ok().flatten() {
                chat.messages.retain(|message| message.timestamp > through);
                // Nothing newer than the deletion: leave the chat deleted.
                if existing.is_none() && chat.messages.is_empty() {
                    continue;
                }
            }
            if metadata || existing.is_none() {
                let subject_known = chat.name.is_some()
                    || existing
                        .as_ref()
                        .is_some_and(|chat| chat.group_subject_known);
                let named_channel = existing
                    .as_ref()
                    .filter(|known| known.is_channel() && keeps_its_name(known));
                let name = match chat.name {
                    // The server's list names a channel; history may not.
                    _ if named_channel.is_some() => named_channel
                        .map(|known| known.name.clone())
                        .unwrap_or_default(),
                    Some(name) if ChatKind::from_id(&id) == ChatKind::Group => name,
                    Some(name) if !name.is_empty() => {
                        // Prefer the phone's address-book name for direct chats.
                        let contact = self.contacts.entry(id.clone()).or_insert_with(|| Contact {
                            id: id.clone(),
                            full_name: None,
                            first_name: None,
                            push_name: None,
                            saved: false,
                        });
                        // A channel may be titled `24-7`; only a direct chat's is a number.
                        let number_only = ChatKind::from_id(&id) == ChatKind::Direct
                            && crate::model::is_number_only(&name);
                        if contact.full_name.is_none() && !number_only {
                            contact.full_name = Some(name.clone());
                            let contact = contact.clone();
                            let _ = self.archive.upsert_contact(&contact);
                            self.emit(Event::Contacts(vec![contact]));
                        }
                        self.chat_name(&id, None)
                    }
                    _ => existing
                        .as_ref()
                        .map_or_else(|| self.chat_name(&id, None), |chat| chat.name.clone()),
                };
                let mut row = Chat::new(id.clone(), name);
                row.group_subject_known = subject_known;
                row.last_activity = chat.last_activity;
                row.unread = existing.as_ref().map_or(0, |existing| existing.unread);
                row.archived = chat
                    .archived
                    .unwrap_or_else(|| existing.as_ref().is_some_and(|row| row.archived));
                row.pinned_at = chat
                    .pinned_at
                    .unwrap_or_else(|| existing.as_ref().map_or(0, |row| row.pinned_at));
                row.pinned = chat.pinned_at.map_or_else(
                    || existing.as_ref().is_some_and(|row| row.pinned),
                    |when| when > 0,
                );
                row.muted_until = chat
                    .muted_until
                    .unwrap_or_else(|| existing.as_ref().and_then(|row| row.muted_until));
                row.locked = chat
                    .locked
                    .unwrap_or_else(|| existing.as_ref().is_some_and(|row| row.locked));
                if self.archive.upsert_chat(&row).is_err() {
                    log::warn!("could not store a chat");
                    continue;
                }
                // History has no lock timestamp, so it must not supersede
                // an app-state update already received from the phone.
                if let Some(locked) = chat.locked {
                    let _ = self.archive.set_locked_snapshot(&id, locked);
                }
            }
            if let Some(expiration) = chat.ephemeral_expiration {
                let _ = self.archive.set_ephemeral(
                    &id,
                    expiration,
                    chat.ephemeral_setting_timestamp.unwrap_or_default(),
                );
            }
            if ChatKind::from_id(&id) == ChatKind::Group {
                self.request_group_info(&id, false);
            }
            let count = chat.messages.len();
            let mut added = 0;
            let mut repeated = 0;
            let mut removed = 0;
            let mut failed = 0;
            let mut secrets = HashMap::new();
            let mut sealed = 0;
            let mut unopened = 0;
            // The chunk's own secrets first: an encrypted edit may come
            // before the original it was made with.
            for message in &chat.messages {
                if let Some(secret) = message
                    .poll_secret
                    .as_deref()
                    .filter(|secret| secret.len() == 32)
                {
                    secrets.insert(message.id.clone(), secret.to_vec());
                }
            }
            for mut message in chat.messages {
                if self.message_was_removed(&id, &message.id) {
                    removed += 1;
                    continue;
                }
                if let Some(edit) = message.sealed_edit.take() {
                    sealed += 1;
                    let Some((body, secret)) = self.open_history_edit(
                        &id,
                        &message.id,
                        message.sender.as_deref(),
                        message.from_me,
                        &edit,
                        &secrets,
                    ) else {
                        // Without the original's secret there is nothing
                        // to show; the original, if filed, stays as it was.
                        unopened += 1;
                        continue;
                    };
                    if !fill_from_edit(&mut message, &body, secret) {
                        unopened += 1;
                        continue;
                    }
                }
                if let Some(secret) = message
                    .poll_secret
                    .as_deref()
                    .filter(|secret| secret.len() == 32)
                {
                    secrets.insert(message.id.clone(), secret.to_vec());
                }
                let poll_creator = if message.from_me {
                    self.me()
                } else {
                    message.sender.clone().unwrap_or_else(|| chat.id.clone())
                };
                let sender = if message.from_me {
                    self.me()
                } else {
                    message
                        .sender
                        .as_deref()
                        .map(|sender| self.canonical_str(sender))
                        .unwrap_or_else(|| id.clone())
                };
                if let Some(push_name) = message.push_name.as_deref()
                    && !message.from_me
                {
                    self.remember_push_name(&sender, push_name);
                }
                let reactions = message
                    .reactions
                    .into_iter()
                    .map(|(who, from_me, emoji)| Reaction {
                        sender: if from_me {
                            self.me()
                        } else {
                            who.as_deref()
                                .map(|who| self.canonical_str(who))
                                .unwrap_or_else(|| id.clone())
                        },
                        from_me,
                        emoji,
                    })
                    .collect();
                let quoted = message.quoted.map(|quoted| {
                    let sender = self.canonical_str(&quoted.sender);
                    Quoted {
                        chat: quoted.chat.as_deref().map(|chat| self.canonical_str(chat)),
                        sender_name: self.name_for(&sender),
                        sender,
                        ..quoted
                    }
                });
                let mentions = self.mentions_of(&message.mentions);
                // A direct chat's receipt times date its ticks. A group's may
                // be partial, so they only fill in "Message info".
                let group = ChatKind::from_id(&id) == ChatKind::Group;
                // A zero timestamp means the time is unknown: kept, it would
                // win `min()` and date the tick to the Unix epoch.
                let first = |at: fn(&wa::UserReceipt) -> Option<i64>| {
                    message
                        .receipts
                        .iter()
                        .filter_map(at)
                        .filter(|&at| at > 0)
                        .min()
                };
                let read = matches!(message.status, Delivery::Read | Delivery::Played);
                let delivered_at = first(|receipt| receipt.receipt_timestamp)
                    .filter(|_| !group && (read || message.status == Delivery::Delivered));
                let read_at = first(|receipt| receipt.read_timestamp).filter(|_| !group && read);
                let mut row = Message {
                    id: message.id,
                    chat: id.clone(),
                    sender,
                    sender_name: if message.from_me {
                        None
                    } else {
                        message.push_name
                    },
                    from_me: message.from_me,
                    timestamp: message.timestamp,
                    content: message.content,
                    status: message.status,
                    delivered_at,
                    read_at,
                    quoted,
                    reactions,
                    history_order: message.history_order,
                    edited: message.edited,
                    mentions,
                    forwarded: message.forwarded,
                    thumbnail: message.thumbnail,
                };
                let mut poll_history_received = false;
                let raw =
                    ensure_message_secret(message.raw, secrets.get(&row.id).map(Vec::as_slice));
                if matches!(row.content, Content::Poll { .. }) {
                    if let Ok(raw) = wa::Message::decode_from_slice(&raw) {
                        self.remember_poll(
                            &row,
                            &raw,
                            &poll_creator,
                            message.poll_secret.as_deref(),
                        );
                    }
                    poll_history_received = self.history_poll_votes(&row, &message.poll_votes);
                }
                // History replays and on-demand chunks can repeat a message the
                // archive already holds; keep the files it already downloaded.
                let mut keep_raw = false;
                let mut existed = false;
                let mut live_location_changed = false;
                let existing = self.archive.message(&id, &row.id).ok().flatten();
                // A transcript already on screen is not paged again, so a
                // status history moves forward, such as a voice message the
                // phone played, is sent to it.
                let status_advanced = existing
                    .as_ref()
                    .is_some_and(|existing| existing.status < row.status);
                // What the info panel listed for this row before it lands,
                // so a change to its pictures, documents or links is told.
                let before = existing.as_ref().map(|existing| existing.content.clone());
                if let Some(existing) = existing {
                    existed = true;
                    row.content.keep_local_paths(&existing.content);
                    if row.edited {
                        row.content.keep_attachment_details(&existing.content);
                    }
                    keep_live_location_notice(&mut row.content, &existing);
                    // A repeated original must not undo a later edit or revoke.
                    if (existing.edited && !row.edited)
                        || matches!(existing.content, Content::Revoked)
                    {
                        let original =
                            std::mem::replace(&mut row.content, existing.content.clone());
                        row.content.keep_attachment_details(&original);
                        row.edited = existing.edited;
                        row.quoted = existing.quoted;
                        row.mentions = existing.mentions;
                        row.thumbnail = existing.thumbnail.clone();
                        keep_raw = true;
                    }
                    live_location_changed = matches!(
                        (&existing.content, &row.content),
                        (Content::LiveLocation { .. }, Content::LiveLocation { .. })
                    ) && existing.content != row.content;
                }
                if let Err(error) = self.archive.insert_with_call_log_state(
                    &row,
                    (!keep_raw).then_some(raw.as_slice()),
                    true,
                ) {
                    failed += 1;
                    log::warn!("could not store a history message: {error}");
                } else {
                    if live_location_changed || status_advanced {
                        self.emit_message(&id, &row.id);
                    }
                    self.retire_local_call_twins(&row);
                    if existed {
                        repeated += 1;
                    } else {
                        added += 1;
                    }
                    if before.as_ref() != Some(&row.content)
                        && (before.as_ref().is_some_and(Content::listable)
                            || row.content.listable())
                    {
                        media_changed_in.insert(id.clone());
                    }
                }
                self.settle_early_events(&id, &row.id);
                if group {
                    self.file_history_receipts(&id, &row.id, &message.receipts);
                }
                if let Some(edit) = &message.edit_id {
                    self.record_edit_id(&id, edit, &row.id);
                    // If the edit's id was already known, a read naming it
                    // has been waiting under this message.
                    self.apply_waiting_receipts(&id, &row.id);
                }
                if matches!(row.content, Content::Poll { .. }) {
                    if poll_history_received {
                        let _ = self.archive.mark_poll_history(&id, &row.id);
                        self.poll_history.finish(&id, &row.id);
                    }
                    self.emit_message(&id, &row.id);
                }
            }
            if !metadata && self.older.pending.contains_key(&id) {
                log::info!(
                    "history reload: archived added={added}, repeated={repeated}, removed={removed}, failed={failed}"
                );
            }
            if sealed > 0 {
                log::info!("history: encrypted edits={sealed}, not opened={unopened}");
            }
            for reaction in chat.reactions {
                self.apply_history_reaction(&id, reaction, &secrets);
            }
            let had_pins = !chat.pins.is_empty();
            for pin in chat.pins {
                let written = if pin.pinned {
                    let secs = if pin.duration_secs == 0 {
                        PIN_SECS
                    } else {
                        i64::from(pin.duration_secs)
                    };
                    self.archive.pin_from(
                        &id,
                        &pin.target,
                        pin.at,
                        pin.at.saturating_add(secs),
                        &pin.pinner,
                    )
                } else {
                    self.archive
                        .set_pin(&id, &pin.target, false, pin.at, 0, &pin.pinner)
                };
                if let Err(error) = written {
                    log::warn!("could not store a history pin: {error}");
                }
            }
            if had_pins {
                self.emit_pins(&id);
            }
            for update in chat.poll_updates {
                let sender = if update.from_me {
                    self.me()
                } else {
                    update.sender.unwrap_or_else(|| chat.id.clone())
                };
                self.ingest_poll_vote(
                    &id,
                    &update.id,
                    &sender,
                    update.from_me,
                    update.timestamp,
                    &update.update,
                );
            }
            for revoked in chat.revoked {
                if self
                    .archive
                    .message(&id, &revoked)
                    .ok()
                    .flatten()
                    .is_some_and(|old| old.content.listable())
                {
                    media_changed_in.insert(id.clone());
                }
                self.revoke_here(&id, &revoked);
            }
            for clip in chat.clips {
                let sender = if clip.from_me {
                    self.me()
                } else {
                    clip.sender
                        .as_deref()
                        .map(|sender| self.canonical_str(sender))
                        .unwrap_or_else(|| id.clone())
                };
                self.file_motion_clip(&id, &clip.parent, &sender, &clip.raw);
            }
            if (metadata || existing.is_none())
                && let Some(snapshot_unread) = chat.unread
            {
                if snapshot_unread == 0 {
                    let _ = self
                        .archive
                        .mark_history_read_through(&id, chat.last_activity);
                } else {
                    let unread = self
                        .archive
                        .history_unread(&id, snapshot_unread)
                        .unwrap_or(0);
                    let unread = existing
                        .as_ref()
                        .map_or(unread, |existing| existing.unread.max(unread));
                    let _ = self.archive.set_unread(&id, unread);
                }
            }
            if (metadata || existing.is_none())
                && let Some(marked) = chat.marked_unread
            {
                let _ = self.archive.history_marked_unread(&id, marked);
            }
            if chat.more_on_phone == Some(false) {
                // The phone holds nothing older (or will not share it): later
                // sessions skip asking instead of waiting out a silent phone.
                let _ = self.archive.set_history_start(&id);
            }
            filed.push((id, count, chat.more_on_phone));
        }
        self.pump_poll_votes();
        self.pump_poll_history();
        for (id, _, _) in &filed {
            self.emit_chat(id);
        }
        for chat in media_changed_in {
            self.emit(Event::ChatSharedChanged(chat));
        }
        filed
    }
}
