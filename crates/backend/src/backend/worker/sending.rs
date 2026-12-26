//! Sends text, contacts, and locations, and files outgoing rows.

use super::*;

impl Worker {
    pub(super) fn ephemeral_expiration(&self, chat: &str) -> Option<u32> {
        self.archive
            .ephemeral_expiration(chat)
            .ok()
            .flatten()
            .filter(|expiration| *expiration > 0)
    }

    pub(super) fn default_ephemeral_expiration(&self) -> Option<u32> {
        self.archive
            .meta("default_ephemeral_expiration")
            .ok()
            .flatten()
            .and_then(|value| value.parse().ok())
    }

    pub(super) fn apply_ephemeral(&self, chat: &str, message: &mut wa::Message) -> Option<u32> {
        apply_ephemeral_expiration(message, self.ephemeral_expiration(chat))
    }

    /// Settles what a server ack is for: a message of ours waiting for its
    /// server time, a direct disappearing-timer change waiting for acceptance,
    /// or neither yet, held briefly in case the timer change names it.
    pub(super) fn server_ack(&mut self, ack: &wa_events::ServerAck) {
        if ack.class.as_deref() != Some("message") {
            return;
        }
        match self.awaiting_ack.get(&ack.id).cloned() {
            Some(AwaitingAck::Message(chat)) => self.place_sent_message(chat, ack),
            Some(AwaitingAck::Timer(_)) => self.settle_timer_ack(ack),
            // An ack can outrun the completion that names the timer change it
            // belongs to; hold it briefly, bounded in time and count.
            None => self.hold_early_ack(ack),
        }
    }

    /// Moves a message we sent to the time WhatsApp's server acknowledged it.
    /// Only the first ack with a time counts: a resend after a retry receipt
    /// is acked again, later, and must not move the message down the chat.
    /// An ack without a usable time leaves the message waiting for one.
    pub(super) fn place_sent_message(&mut self, chat: ChatId, ack: &wa_events::ServerAck) {
        let Some(at) = ack.timestamp.filter(|_| ack.error.is_none()) else {
            return;
        };
        match self.archive.restamp_sent(&chat, &ack.id, at.as_secs()) {
            Ok(changed) => {
                self.awaiting_ack.remove(&ack.id);
                if changed {
                    self.emit_message(&chat, &ack.id);
                    self.emit_chat(&chat);
                }
            }
            // Still awaited, so a later ack can place it.
            Err(error) => log::warn!("could not move a sent message to the server's time: {error}"),
        }
    }

    pub(super) fn set_status(&mut self, status: LinkStatus) {
        if self.status != status {
            log::info!("link: {}", status.log_label());
            if matches!(status, LinkStatus::Connected) {
                // The phone may have history for us again.
                self.prefetch.on_connected();
            }
            // Dropping the link ends what was in flight. An idle list has
            // nothing new to tell the window.
            let mut blocks_changed = false;
            if !status.is_connected() {
                blocks_changed = self.blocklist.loading || self.blocklist.pending;
                self.blocklist.invalidate();
                if matches!(status, LinkStatus::LoggedOut) {
                    blocks_changed |= self.blocklist.ids.take().is_some();
                }
            }
            self.status = status.clone();
            self.emit(Event::Link(status));
            if blocks_changed {
                self.publish_blocklist(None);
            }
        }
    }

    /// Save the same audience the protocol library uses to encrypt the send.
    pub(super) fn save_group_recipients(
        &self,
        chat: &str,
        id: &str,
        recipients: &[String],
    ) -> bool {
        let recipients: Vec<_> = recipients
            .iter()
            .map(|id| self.canonical_str(id))
            .filter(|id| !self.is_me(id))
            .collect();
        match self
            .archive
            .snapshot_group_recipients(chat, id, &recipients)
        {
            Ok(()) => true,
            Err(error) => {
                log::warn!("could not save the group message audience: {error}");
                false
            }
        }
    }

    /// The client, only while its connection is up. The handle outlives a
    /// dropped connection (it stays through every reconnect), so a send that
    /// only checked for it went out on a closed socket and failed with
    /// "client is not connected" instead of going back to the composer.
    pub(super) fn connected_client(&self) -> Option<Arc<Client>> {
        self.client
            .clone()
            .filter(|client| client.is_socket_connected())
    }

    /// Hands a send that cannot go out back to the app.
    pub(super) fn refuse(
        &self,
        chat: ChatId,
        quoting: Option<crate::model::ReplyTarget>,
        unsent: Unsent,
        reason: Refusal,
    ) {
        self.emit(Event::SendRefused {
            chat,
            quoting,
            unsent,
            reason,
        });
    }

    /// Dispatches composed text with its explicit quote target and restores it on refusal.
    pub(super) fn send_text(
        &mut self,
        chat: ChatId,
        text: String,
        quoting: Option<crate::model::ReplyTarget>,
        mentions: Vec<String>,
        preview: Option<crate::model::ComposedPreview>,
    ) {
        let (context, shown) = match self.quote_target(&chat, quoting.as_ref()) {
            Ok(Some((context, shown))) => (Some(context), Some(shown)),
            Ok(None) => (None, None),
            Err(reason) => {
                self.refuse(chat, quoting, Unsent::Text(text), reason);
                return;
            }
        };
        let (Some(client), Some(jid)) = (self.connected_client(), Self::jid_of(&chat)) else {
            self.refuse(chat, quoting, Unsent::Text(text), Refusal::Offline);
            return;
        };
        let mut mentions = mentions;
        if self.wants_mention_all(&chat, &text) {
            crate::mentions::push_everyone_id(&mut mentions);
        }
        let (mut message, content, thumbnail) =
            self.compose_text(text, context, &mentions, preview);
        let expiration = self.apply_ephemeral(&chat, &mut message);
        let mentions = self.mentions_of(&mentions);
        let id = client.generate_message_id().into_string();
        let row = Message {
            id: id.clone(),
            chat: chat.clone(),
            sender: self.me(),
            sender_name: None,
            from_me: true,
            timestamp: crate::util::now(),
            content,
            status: Delivery::Pending,
            delivered_at: None,
            read_at: None,
            quoted: shown,
            reactions: Vec::new(),
            history_order: None,
            edited: false,
            mentions,
            forwarded: false,
            thumbnail,
        };
        self.store_message(row, Some(message.encode_to_vec()), None);
        tokio::spawn(send_outgoing(
            client,
            self.commands.clone(),
            chat,
            jid,
            id,
            message,
            expiration,
            None,
        ));
    }

    /// Builds the outgoing body, its stored content and thumbnail. A preview
    /// goes along only when the phone setting allows it and it describes the
    /// first link of the text, so an edited text never carries a stale card.
    pub(super) fn compose_text(
        &self,
        text: String,
        context: Option<wa::ContextInfo>,
        mentions: &[String],
        preview: Option<crate::model::ComposedPreview>,
    ) -> (wa::Message, Content, Option<Vec<u8>>) {
        let mut message = outgoing_text(text.clone(), context, mentions);
        let matched = preview
            .filter(|_| !self.link_previews.disabled)
            .and_then(|preview| {
                let link = crate::safety::first_link(&text)?;
                (crate::safety::preview_url(&link).as_deref()
                    == crate::safety::preview_url(&preview.preview.url).as_deref())
                .then_some((link, preview))
            });
        let Some((link, preview)) = matched else {
            return (message, Content::text(text), None);
        };
        attach_preview(&mut message, &link, &preview);
        let crate::model::ComposedPreview { preview, thumbnail } = preview;
        (
            message,
            Content::Text {
                text,
                preview: Some(preview),
            },
            thumbnail,
        )
    }

    /// Reads the page behind a link for the composer, replacing a fetch still
    /// running. Nothing is fetched while the phone has previews disabled.
    pub(super) fn fetch_link_preview(&mut self, url: String) {
        if let Some(previous) = self.link_previews.fetch.take() {
            previous.abort();
        }
        if self.link_previews.disabled {
            self.emit(Event::LinkPreview { url, preview: None });
            return;
        }
        let events = self.events.clone();
        let waker = self.waker.clone();
        self.link_previews.fetch = Some(tokio::spawn(async move {
            let preview = link_preview::fetch(url.clone()).await;
            let _ = events.send(Event::LinkPreview { url, preview });
            waker.wake();
        }));
    }

    /// Sends a contact card for one of the reader's contacts. It carries the
    /// name as it is shown here and the number, which is all WhatsApp needs to
    /// let the receiver save the contact or message them.
    pub(super) fn send_contact(&mut self, chat: ChatId, contact: &str, name: String) {
        let Some(phone) = crate::model::phone_of(contact) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "This contact has no phone number").into_owned(),
            ));
            return;
        };
        let (Some(client), Some(jid)) = (self.connected_client(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Connect to WhatsApp to send this contact")
                    .into_owned(),
            ));
            return;
        };
        let name = card_line(&name);
        let vcard = contact_vcard(&name, phone);
        let mut message = outgoing_contact(&name, &vcard);
        let expiration = self.apply_ephemeral(&chat, &mut message);
        let id = client.generate_message_id().into_string();
        let row = Message {
            id: id.clone(),
            chat: chat.clone(),
            sender: self.me(),
            sender_name: None,
            from_me: true,
            timestamp: crate::util::now(),
            content: Content::Contact {
                display_name: name,
                vcard,
            },
            status: Delivery::Pending,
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
        self.store_message(row, Some(message.encode_to_vec()), None);
        tokio::spawn(send_outgoing(
            client,
            self.commands.clone(),
            chat,
            jid,
            id,
            message,
            expiration,
            None,
        ));
    }

    /// Sends a spot as a location, keeping the row locally the way a phone
    /// does, so the bubble shows before the phone acknowledges it.
    pub(super) fn send_location(
        &mut self,
        chat: ChatId,
        latitude: f64,
        longitude: f64,
        quoting: Option<crate::model::ReplyTarget>,
    ) {
        let unsent = || Unsent::Location {
            latitude,
            longitude,
        };
        let (context, shown) = match self.quote_target(&chat, quoting.as_ref()) {
            Ok(Some((context, shown))) => (Some(context), Some(shown)),
            Ok(None) => (None, None),
            Err(reason) => {
                self.refuse(chat, quoting, unsent(), reason);
                return;
            }
        };
        let (Some(client), Some(jid)) = (self.connected_client(), Self::jid_of(&chat)) else {
            self.refuse(chat, quoting, unsent(), Refusal::Offline);
            return;
        };
        let mut message = outgoing_location(latitude, longitude, context);
        let expiration = self.apply_ephemeral(&chat, &mut message);
        let id = client.generate_message_id().into_string();
        let row = Message {
            id: id.clone(),
            chat: chat.clone(),
            sender: self.me(),
            sender_name: None,
            from_me: true,
            timestamp: crate::util::now(),
            content: Content::Location {
                latitude,
                longitude,
                name: None,
                address: None,
            },
            status: Delivery::Pending,
            delivered_at: None,
            read_at: None,
            quoted: shown,
            reactions: Vec::new(),
            history_order: None,
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        };
        self.store_message(row, Some(message.encode_to_vec()), None);
        tokio::spawn(send_outgoing(
            client,
            self.commands.clone(),
            chat,
            jid,
            id,
            message,
            expiration,
            None,
        ));
    }

    /// Archives and sends an uploaded attachment message, then resolves its turn.
    pub(super) fn outbound(
        &mut self,
        chat: ChatId,
        row: Message,
        raw: Vec<u8>,
        turn: Option<SendTurn>,
    ) {
        let done = match turn {
            // Staged before a sign-out: the account it was meant for is gone.
            // Dropping `done` lets the next one in line go.
            Some(turn) if turn.generation != self.privacy.generation => return,
            // The reader cancelled first, even if this was already queued: the
            // strip has left, so nothing may reach the chat. Past this point
            // a cancel finds the message committed and changes nothing.
            Some(turn) if !turn.gate.commit() => {
                if let Some(path) = row.content.media().and_then(|media| media.path.clone()) {
                    self.drop_cached_media(&[path]);
                }
                return;
            }
            Some(turn) => Some(turn.done),
            None => None,
        };
        self.sticker_sends.uploads.remove(&row.id);
        // A row filed before its upload, like a sticker's, may have moved to
        // the chat's phone number since.
        let chat = self.canonical_str(&chat);
        let row = Message {
            chat: chat.clone(),
            ..row
        };
        // It may also have been deleted or cleared since: what the chat would
        // not keep is not sent.
        if self.removal_requested(&chat, &row.id)
            || self.removed_from_chat(&chat, &row.id, row.timestamp)
        {
            self.settle_unsent(&chat, &row.id);
            return;
        }
        let id = row.id.clone();
        if let Err(error) = self.store_and_send(chat.clone(), row, raw, done) {
            self.emit(Event::Error(error));
            self.settle_unsent(&chat, &id);
        }
    }

    /// Stores a row with its final body and sends it, or says why it could not.
    pub(super) fn store_and_send(
        &mut self,
        chat: ChatId,
        row: Message,
        raw: Vec<u8>,
        done: Option<oneshot::Sender<()>>,
    ) -> Result<(), String> {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            return Err(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            );
        };
        let Ok(mut message) = wa::Message::decode_from_slice(&raw) else {
            return Err(
                crate::i18n::gettext(self.locale, "Could not encode the attachment").into_owned(),
            );
        };
        let expiration = self.apply_ephemeral(&chat, &mut message);
        let raw = attachment_archive_raw(&message);
        let id = row.id.clone();
        // The upload's download keys live only in this write, so a row that
        // could not keep them is not sent.
        if !self.store_message(row, Some(raw), None) {
            return Err(crate::i18n::gettext(
                self.locale,
                "Could not save the message, so it was not sent",
            )
            .into_owned());
        }
        tokio::spawn(send_outgoing(
            client,
            self.commands.clone(),
            chat,
            jid,
            id,
            message,
            expiration,
            done,
        ));
        Ok(())
    }

    /// Marks a filed row whose send was dropped as failed, so its clock does
    /// not wait for a send that never comes.
    pub(super) fn settle_unsent(&mut self, chat: &str, id: &str) {
        if !matches!(self.archive.message(chat, id), Ok(Some(row)) if row.status == Delivery::Pending)
        {
            return;
        }
        self.awaiting_ack.remove(id);
        let _ = self
            .archive
            .set_status(chat, id, Delivery::Failed, crate::util::now());
        self.emit_message(chat, id);
        self.emit_chat(chat);
    }
}

impl Worker {
    /// Files the result of a send.
    pub(super) fn message_sent(&mut self, chat: ChatId, id: String, error: Option<String>) {
        let completed =
            self.interactive_sending
                .iter()
                .find_map(|((pending_chat, source), pending_id)| {
                    (pending_chat == &chat && pending_id == &id).then(|| source.clone())
                });
        if let Some(message) = completed {
            self.interactive_sending
                .remove(&(chat.clone(), message.clone()));
            self.emit(Event::InteractiveReplyState {
                chat: chat.clone(),
                message,
                pending: false,
            });
        }
        if id.is_empty() {
            // This is a command failure, not a failed message send.
            if let Some(error) = error {
                self.emit(Event::Error(failure_text(self.locale, &error)));
            }
            return;
        }
        // A row filed before its upload may have moved to the chat's
        // phone number since.
        let chat = self.canonical_str(&chat);
        let status = match &error {
            Some(_) => Delivery::Failed,
            None => Delivery::Sent,
        };
        if error.is_some() {
            // A failed send is never acked; a retry stores the row again.
            self.awaiting_ack.remove(&id);
        }
        let _ = self
            .archive
            .set_status(&chat, &id, status, crate::util::now());
        self.emit_message(&chat, &id);
        self.emit_chat(&chat);
        self.advance_serial_forward(&id);
        if let Some(error) = error {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Message not sent: {error}")
                    .replace("{error}", &failure_text(self.locale, &error)),
            ));
        }
    }
}
