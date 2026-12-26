//! Delivery, read, and played receipts, in and out.

use super::*;

impl Worker {
    /// Marks a chat unread, here and on the linked devices.
    pub(super) fn mark_unread(&mut self, chat: ChatId) {
        match self.archive.mark_unread(&chat) {
            Ok(marked) => {
                self.emit_chat(&chat);
                if marked {
                    self.pump_read_sync();
                }
            }
            Err(error) => self.emit(Event::Error(error.to_string())),
        }
    }

    /// Settles the attempt to sync a chat as read.
    pub(super) fn read_sync_finished(&mut self, chat: ChatId, through: i64, success: bool) {
        if !self
            .read_sync
            .finish(&chat, through, success, Instant::now())
        {
            return;
        }
        if success {
            let _ = self.archive.finish_read_sync(&chat, through);
            self.pump_read_sync();
        }
    }

    /// Settles the attempt to sync a chat as unread.
    pub(super) fn unread_sync_finished(&mut self, chat: ChatId, marked_at: i64, success: bool) {
        if !self
            .read_sync
            .finish_unread(&chat, marked_at, success, Instant::now())
        {
            return;
        }
        if success {
            let _ = self.archive.finish_unread_sync(&chat, marked_at);
            self.pump_read_sync();
        }
    }
}

/// Whether a read or played receipt addressed to `to` goes out. `wanted` is the
/// reader's own setting for this kind of receipt.
///
/// The library's persisted privacy value is refreshed during connection setup,
/// which can finish after messages arrive and does not track later phone edits.
/// Check the account before disclosing a read/play; an unavailable setting is
/// not permission to send a receipt. Chat-state sync does not use this gate.
pub(super) async fn receipt_allowed(
    client: &Client,
    to: &Jid,
    commands: &mpsc::UnboundedSender<Command>,
    wanted: bool,
) -> bool {
    if to.is_group() {
        return wanted;
    }
    match client.fetch_privacy_settings().await {
        Ok(settings) => {
            let allowed = account_allows_receipts(&settings);
            let _ = commands.send(Command::ReceiptsPrivacy { disabled: !allowed });
            let hides = client
                .persistence_manager()
                .get_device_snapshot()
                .read_receipts_disabled;
            receipt_goes(to, wanted, allowed, hides)
        }
        Err(error) => {
            log::debug!("receipt withheld: account privacy unavailable: {error}");
            false
        }
    }
}

/// Whether a receipt outside groups goes out. With receipts on it goes to the
/// sender. With them off in the account, WhatsApp still tells our own devices,
/// as `read-self` or `played-self`, so the phone stops counting the message as
/// unread (#834) or unheard (#501). whatsapp-rust sends that form when it knows
/// they are off (`library_hides`), and only to a person: a status or a
/// broadcast list would get the visible one. Until it knows, nothing goes, so
/// the sender never learns of a read or play the account hides.
pub(super) fn receipt_goes(
    to: &Jid,
    wanted: bool,
    account_allows: bool,
    library_hides: bool,
) -> bool {
    if account_allows {
        return wanted;
    }
    library_hides && !to.is_status_broadcast() && !to.is_broadcast_list()
}

/// Read receipts grouped by where they go, each with the message ids it
/// names. A group's carry each message's sender. A message received through
/// a broadcast list goes back to that list with its sender, which is how
/// WhatsApp addresses a list message's receipt; the others go to the chat.
pub(super) fn read_receipt_batches(
    is_group: bool,
    ids: Vec<(String, String, Option<String>)>,
) -> BTreeMap<(Option<String>, Option<String>), Vec<String>> {
    let mut batches: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for (id, sender, list) in ids {
        let sender = (is_group || list.is_some()).then_some(sender);
        batches.entry((list, sender)).or_default().push(id);
    }
    batches
}

impl Worker {
    pub(super) fn on_receipt(&mut self, receipt: &wa_events::Receipt) {
        self.learn_source(&receipt.source);
        let chat = self.canonical(&receipt.source.chat);
        log::debug!(
            "receipt {:?} from {} (chat {chat}, from me: {}, offline: {}) for {:?}",
            receipt.r#type,
            receipt.source.sender,
            receipt.source.is_from_me,
            receipt.offline,
            receipt.message_ids
        );
        let status = match receipt.r#type {
            ReceiptType::Delivered => Delivery::Delivered,
            // An inactive-device receipt still means delivered.
            ReceiptType::Inactive => Delivery::Delivered,
            ReceiptType::Read => Delivery::Read,
            ReceiptType::Played => Delivery::Played,
            ReceiptType::ReadSelf | ReceiptType::PlayedSelf => {
                let played = receipt.r#type == ReceiptType::PlayedSelf;
                // The receipt time is when the phone read, not the position
                // it read through. A delayed receipt must leave newer messages.
                let mut read = vec![chat.clone()];
                let live_elsewhere = !receipt.offline && !receipt.source.chat.is_status_broadcast();
                let mut elsewhere: Vec<(ChatId, Vec<String>, Option<i64>)> = Vec::new();
                for id in &receipt.message_ids {
                    // A contact's broadcast-list message is filed in the chat
                    // with them, while its read names the list.
                    let chat = if receipt.source.chat.is_broadcast_list() {
                        self.archive
                            .broadcast_list_chat(&chat, id)
                            .ok()
                            .flatten()
                            .unwrap_or_else(|| chat.clone())
                    } else {
                        chat.clone()
                    };
                    let target = self
                        .archive
                        .receipt_target(&chat, id)
                        .unwrap_or_else(|_| id.to_string());
                    match self.archive.message(&chat, &target) {
                        Ok(Some(message)) if !message.from_me => {
                            let _ = self.archive.mark_read_to(&chat, &target);
                            if played {
                                self.store_played(&chat, &target);
                            }
                            if live_elsewhere {
                                if let Some((_, ids, read_through)) =
                                    elsewhere.iter_mut().find(|(c, _, _)| *c == chat)
                                {
                                    ids.push(id.to_string());
                                    *read_through =
                                        Some(read_through.map_or(message.timestamp, |current| {
                                            current.max(message.timestamp)
                                        }));
                                } else {
                                    elsewhere.push((
                                        chat.clone(),
                                        vec![id.to_string()],
                                        Some(message.timestamp),
                                    ));
                                }
                            }
                        }
                        // Offline, messages are filed in batches after their
                        // receipts: the read applies once the message is.
                        Ok(None) if !receipt.source.chat.is_status_broadcast() => {
                            self.early.wait_read(&chat, &target, played);
                        }
                        _ => {}
                    }
                    if !read.contains(&chat) {
                        read.push(chat);
                    }
                }
                for chat in read {
                    self.emit_chat(&chat);
                }
                for (chat, ids, read_through) in elsewhere {
                    self.emit(Event::ReadElsewhere {
                        chat,
                        ids,
                        read_through,
                    });
                }
                return;
            }
            // Own-device delivery counts as read only in the self chat.
            ReceiptType::Sender if chat == self.me() => Delivery::Read,
            _ => return,
        };
        let at = receipt.timestamp.as_secs();
        // A receipt for an edit is about the message that was edited.
        let mut message_ids: Vec<String> = Vec::with_capacity(receipt.message_ids.len());
        for id in &receipt.message_ids {
            let target = self
                .archive
                .receipt_target(&chat, id)
                .unwrap_or_else(|_| id.to_string());
            if !message_ids.contains(&target) {
                message_ids.push(target);
            }
        }
        if ChatKind::from_id(&chat) == ChatKind::Group {
            let recipient = self.canonical(&receipt.source.sender);
            if self.is_me(&recipient) {
                return;
            }
            for id in &message_ids {
                // A receipt for a message we have not archived yet is kept
                // until the message arrives; see `settle_early_receipts`.
                if self
                    .archive
                    .message(&chat, id)
                    .ok()
                    .flatten()
                    .is_some_and(|row| !row.from_me)
                {
                    continue;
                }
                match self
                    .archive
                    .group_receipt(&chat, id, &recipient, status, at)
                {
                    Ok(true) => self.emit_message(&chat, id),
                    Ok(false) => {}
                    Err(error) => log::warn!("could not file a group receipt: {error}"),
                }
                if self.watching_receipts(&chat, id) {
                    self.emit_receipts();
                }
            }
            self.emit_chat(&chat);
            return;
        }
        let mut newest = 0;
        let mut changed = 0;
        for id in &message_ids {
            if !receipt.source.chat.is_status_broadcast()
                && matches!(self.archive.message(&chat, id), Ok(None))
            {
                let recipient = chat.clone();
                if let Err(error) = self.archive.file_receipt(&chat, id, &recipient, status, at) {
                    log::warn!("could not keep an early receipt: {error}");
                }
                continue;
            }
            match self.archive.set_status(&chat, id, status, at) {
                Ok(true) => {
                    changed += 1;
                    self.emit_message(&chat, id);
                }
                Ok(false) => {}
                Err(_error) => log::warn!("could not file a receipt"),
            }
            if let Ok(Some(message)) = self.archive.message(&chat, id) {
                newest = newest.max(message.timestamp);
            }
        }
        log::debug!(
            "receipt moved {changed} of {} messages in {chat} to {status:?}",
            message_ids.len()
        );
        // Read receipts advance all earlier messages.
        if status >= Delivery::Read
            && newest > 0
            && let Ok(ids) = self.archive.advance_statuses(&chat, newest, status, at)
        {
            for id in ids {
                self.emit_message(&chat, &id);
            }
        }
        self.emit_chat(&chat);
    }

    /// Hourly, as opening the archive only does it at startup.
    pub(super) fn prune_waiting_receipts(&mut self) {
        if self.receipts_pruned.elapsed() < Duration::from_secs(60 * 60) {
            return;
        }
        self.receipts_pruned = Instant::now();
        self.early.prune(Instant::now());
        if let Err(error) = self.archive.prune_waiting_receipts() {
            log::warn!("could not drop stale receipts: {error}");
        }
    }

    pub(super) fn watching_receipts(&self, chat: &str, id: &str) -> bool {
        self.receipts_watch
            .as_ref()
            .is_some_and(|(watched, message)| watched == chat && message == id)
    }

    /// Sends the followed message's receipts, with privacy ids resolved as far
    /// as they are known.
    pub(super) fn emit_receipts(&self) {
        let Some((chat, message)) = self.receipts_watch.clone() else {
            return;
        };
        let recipients = match self.archive.receipts(&chat, &message) {
            Ok(recipients) => recipients,
            Err(error) => {
                log::warn!("could not load a message's receipts: {error}");
                return;
            }
        };
        let recipients = recipients
            .into_iter()
            .map(|recipient| crate::model::Recipient {
                id: self.canonical_str(&recipient.id),
                ..recipient
            })
            .filter(|recipient| !self.is_me(&recipient.id))
            .collect();
        self.emit(Event::Receipts(crate::model::MessageReceipts {
            chat,
            message,
            recipients,
        }));
    }

    /// Applies receipts that arrived before one of our messages. Messages we
    /// send from another device reach us after their recipients' receipts
    /// often enough: receipts are handled while messages are still decrypted.
    ///
    /// Such a group message has no saved audience. The group's current members
    /// are the best record of who it went to, so they become its audience;
    /// without one, its ticks could never pass "sent".
    pub(super) fn settle_early_receipts(&mut self, chat: &str, id: &str) {
        if !matches!(self.archive.message(chat, id), Ok(Some(_))) {
            return;
        }
        if ChatKind::from_id(chat) == ChatKind::Group
            && !self.archive.has_group_audience(chat, id).unwrap_or(true)
        {
            let members = self
                .archive
                .chat(chat)
                .ok()
                .flatten()
                .map(|chat| chat.participants)
                .unwrap_or_default();
            if !members.is_empty() {
                self.save_group_recipients(chat, id, &members);
            }
        }
        self.apply_waiting_receipts(chat, id);
    }

    /// Applies the receipts waiting for an archived message, against the
    /// audience already saved for it.
    pub(super) fn apply_waiting_receipts(&mut self, chat: &str, id: &str) {
        if !matches!(self.archive.message(chat, id), Ok(Some(_))) {
            return;
        }
        if ChatKind::from_id(chat) == ChatKind::Group {
            match self.archive.settle_group(chat, id) {
                Ok(true) => self.emit_message(chat, id),
                Ok(false) => {}
                Err(error) => log::warn!("could not apply early group receipts: {error}"),
            }
            if self.watching_receipts(chat, id) {
                self.emit_receipts();
            }
            return;
        }
        match self.archive.settle_direct(chat, id) {
            Ok(Some((status, at))) => {
                self.emit_message(chat, id);
                // As with a live read receipt, earlier messages were read too.
                if status >= Delivery::Read
                    && let Ok(Some(message)) = self.archive.message(chat, id)
                    && let Ok(ids) =
                        self.archive
                            .advance_statuses(chat, message.timestamp, status, at)
                {
                    for id in ids {
                        self.emit_message(chat, &id);
                    }
                }
                self.emit_chat(chat);
            }
            Ok(None) => {}
            Err(error) => log::warn!("could not apply early receipts: {error}"),
        }
    }

    /// Keeps the members' receipts the phone reported for one of our older
    /// group messages. They may be only some of the members.
    pub(super) fn file_history_receipts(
        &mut self,
        chat: &str,
        id: &str,
        receipts: &[wa::UserReceipt],
    ) {
        let mut rows = Vec::new();
        for receipt in receipts {
            let recipient = self.canonical_str(&receipt.user_jid);
            if self.is_me(&recipient) {
                continue;
            }
            for (status, at) in [
                (Delivery::Delivered, receipt.receipt_timestamp),
                (Delivery::Read, receipt.read_timestamp),
                (Delivery::Played, receipt.played_timestamp),
            ] {
                if let Some(at) = at {
                    rows.push((recipient.clone(), status, at));
                }
            }
        }
        if rows.is_empty() {
            return;
        }
        match self.archive.file_receipts(chat, id, &rows) {
            Ok(true) => self.emit_message(chat, id),
            Ok(false) => {}
            Err(error) => log::warn!("could not keep history receipts: {error}"),
        }
    }

    pub(super) fn mark_read(&mut self, chat: ChatId, receipts: bool) {
        let Ok(Some(row)) = self.archive.chat(&chat) else {
            return;
        };
        // Collect before advancing the archive's read position, even with read
        // receipts off: our own devices may still be told (see `receipt_goes`).
        let ids = self
            .archive
            .unread_incoming(&chat, row.unread)
            .unwrap_or_default();
        let _ = self.archive.mark_read(&chat);
        self.emit_chat(&chat);
        // A chat marked unread with nothing pending still tells the phone it
        // was read, which is what takes the phone's mark off.
        if row.unread == 0 && !row.marked_unread {
            return;
        }
        let _ = self.archive.queue_read_sync(&chat);
        self.pump_read_sync();
        self.send_read_receipts(chat, ids, receipts);
    }

    pub(super) fn pump_read_sync(&mut self) {
        if !matches!(self.status, LinkStatus::Connected) || !self.read_sync.ready(Instant::now()) {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        for (chat, through) in self.archive.pending_reads().unwrap_or_default() {
            let Some(jid) = Self::jid_of(&chat) else {
                continue;
            };
            if !self.read_sync.start(&chat, through, Instant::now()) {
                break;
            }
            let client = client.clone();
            let commands = self.commands.clone();
            tokio::spawn(async move {
                // This update is private to our devices, even with blue ticks
                // disabled. Keep the original position when retrying offline
                // reads, not the latest message received since the local read.
                let range = whatsapp_rust::message_range(through, None, Vec::new());
                let result = client
                    .chat_actions()
                    .mark_chat_as_read(&jid, true, Some(range))
                    .await;
                if let Err(error) = &result {
                    log::debug!("chat read state not synced: {error}");
                }
                let _ = commands.send(Command::ReadSyncFinished {
                    chat,
                    through,
                    success: result.is_ok(),
                });
            });
            // Every read-state write uses regular_low. A queue of spawned tasks
            // would each retry the same broken collection before we can back off.
            return;
        }
        // Reads go first: a chat read here and then marked unread again ends
        // unread on the phone too.
        for (chat, marked_at, through) in self.archive.pending_unreads().unwrap_or_default() {
            let Some(jid) = Self::jid_of(&chat) else {
                continue;
            };
            if !self
                .read_sync
                .start_unread(&chat, marked_at, Instant::now())
            {
                break;
            }
            let client = client.clone();
            let commands = self.commands.clone();
            tokio::spawn(async move {
                let range = whatsapp_rust::message_range(through, None, Vec::new());
                let result = client
                    .chat_actions()
                    .mark_chat_as_read(&jid, false, Some(range))
                    .await;
                if let Err(error) = &result {
                    log::debug!("chat unread mark not synced: {error}");
                }
                let _ = commands.send(Command::UnreadSyncFinished {
                    chat,
                    marked_at,
                    success: result.is_ok(),
                });
            });
            break;
        }
    }

    pub(super) fn send_read_receipts(
        &self,
        chat: ChatId,
        ids: Vec<(String, String)>,
        wanted: bool,
    ) {
        if ids.is_empty() {
            return;
        }
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            return;
        };
        let ids = ids
            .into_iter()
            .map(|(id, sender)| {
                let list = self.archive.broadcast_list(&chat, &id).ok().flatten();
                (id, sender, list)
            })
            .collect();
        let batches = read_receipt_batches(jid.is_group(), ids);
        let commands = self.commands.clone();
        tokio::spawn(async move {
            for ((list, sender), ids) in batches {
                let to = match list {
                    Some(list) => match list.parse::<Jid>() {
                        Ok(list) => list,
                        Err(_) => continue,
                    },
                    None => jid.clone(),
                };
                // Each destination is checked right before its receipt: a
                // list gets a visible one where the chat gets a private one.
                if !receipt_allowed(&client, &to, &commands, wanted).await {
                    continue;
                }
                let sender = sender.and_then(|sender| sender.parse::<Jid>().ok());
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                if let Err(error) = client.mark_as_read(&to, sender.as_ref(), &ids).await {
                    log::debug!("read receipt not sent: {error}");
                }
            }
        });
    }

    /// Sends a played receipt for an incoming voice message.
    pub(super) fn mark_played(&mut self, chat: ChatId, message: String, sender: String) {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            return;
        };
        // A message received through a broadcast list is played back to the
        // list, with its sender, like a group's.
        let list = self
            .archive
            .broadcast_list(&chat, &message)
            .ok()
            .flatten()
            .and_then(|list| list.parse::<Jid>().ok());
        let sender = if jid.is_group() || list.is_some() {
            sender.parse::<Jid>().ok()
        } else {
            None
        };
        let to = list.unwrap_or_else(|| jid.clone());
        let commands = self.commands.clone();
        tokio::spawn(async move {
            if !receipt_allowed(&client, &to, &commands, true).await {
                return;
            }
            if let Err(error) = client
                .mark_as_played(&to, sender.as_ref(), &[message.as_str()])
                .await
            {
                log::debug!("played receipt not sent: {error}");
            }
        });
    }
}
