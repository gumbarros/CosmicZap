//! Reactions, in and out.

use super::*;

impl Worker {
    pub(super) fn store_plain_reaction(
        &mut self,
        chat: &str,
        sender: &str,
        from_me: bool,
        reaction: &wa::message::ReactionMessage,
        sent_at: i64,
    ) {
        let Some(target) = reaction
            .key
            .as_option()
            .and_then(|key| key.id.clone())
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        let emoji = reaction_emoji(reaction.text.as_deref(), reaction.grouping_key.as_deref())
            .unwrap_or_default();
        let sent_at = reaction.sender_timestamp_ms.unwrap_or(sent_at);
        let body = HistoryReactionBody::Plain(emoji);
        let reaction = WaitingReaction::new(chat, &target, sender, from_me, body, sent_at);
        self.file_reaction(reaction, None);
    }

    pub(super) fn store_enc_reaction(
        &mut self,
        chat: &str,
        sender: &str,
        from_me: bool,
        message: &wa::Message,
        sent_at: i64,
    ) {
        let Some(env) = extract_secret_encrypted(message) else {
            return;
        };
        if env.kind != SecretEncKind::EncReaction {
            return;
        }
        let Some(target) = env.target_id().filter(|id| !id.is_empty()) else {
            return;
        };
        let body = HistoryReactionBody::Encrypted {
            payload: env.enc_payload.to_vec(),
            iv: env.enc_iv.to_vec(),
        };
        let reaction = WaitingReaction::new(chat, target, sender, from_me, body, sent_at);
        self.file_reaction(reaction, None);
    }

    /// Applies a reaction, or its removal. One whose target is not filed yet
    /// waits for it in `early`: offline, messages are filed in batches, and a
    /// reaction's target may only come with history.
    pub(super) fn file_reaction(
        &mut self,
        reaction: WaitingReaction,
        secrets: Option<&HashMap<String, Vec<u8>>>,
    ) {
        if matches!(
            self.archive.message(&reaction.chat, &reaction.target),
            Ok(None)
        ) {
            self.early.wait_reaction(reaction);
            return;
        }
        let WaitingReaction {
            chat,
            target,
            sender,
            from_me,
            body,
            sent_at,
            ..
        } = reaction;
        if let Some(updated) = self.apply_reaction(&chat, &target, &sender, from_me, body, secrets)
        {
            // As on WhatsApp, someone reacting to one of our messages brings
            // the chat up the list; history (which passes its secrets) and a
            // removed reaction do not.
            let raised = secrets.is_none()
                && !from_me
                && updated.from_me
                && updated
                    .reactions
                    .iter()
                    .any(|reaction| reaction.sender == sender && !reaction.emoji.is_empty());
            self.emit(Event::MessageUpdated(Box::new(updated)));
            if raised {
                let at = (sent_at / 1000).min(crate::util::now());
                if let Err(error) = self.archive.touch_activity(&chat, at) {
                    log::warn!("could not date a chat by its reaction: {error}");
                }
                self.emit_chat(&chat);
            }
        }
    }

    pub(super) fn apply_reaction(
        &self,
        chat: &str,
        target: &str,
        sender: &str,
        from_me: bool,
        body: HistoryReactionBody,
        secrets: Option<&HashMap<String, Vec<u8>>>,
    ) -> Option<Message> {
        let emoji = match body {
            HistoryReactionBody::Plain(emoji) => emoji,
            HistoryReactionBody::Encrypted { payload, iv } => {
                self.decrypt_enc_reaction(chat, target, sender, &payload, &iv, secrets)?
            }
        };
        match self
            .archive
            .set_reaction(chat, target, sender, from_me, &emoji)
        {
            Ok(updated) => updated,
            Err(error) => {
                log::warn!("could not store a reaction: {error}");
                None
            }
        }
    }

    /// Applies the phone's read and the reactions that arrived before this
    /// message was filed. Returns whether the phone had read it.
    pub(super) fn settle_early_events(&mut self, chat: &str, id: &str) -> bool {
        let Ok(Some(message)) = self.archive.message(chat, id) else {
            return false;
        };
        let read = self.early.take_read(chat, id).filter(|_| !message.from_me);
        if read.is_some() {
            let _ = self.archive.mark_read_to(chat, id);
        }
        if read == Some(true) {
            self.store_played(chat, id);
        }
        for waiting in self.early.take_reactions(chat, id) {
            // The sender's privacy id may have been mapped since.
            let sender = self.canonical_str(&waiting.sender);
            self.apply_reaction(chat, id, &sender, waiting.from_me, waiting.body, None);
        }
        read.is_some()
    }

    /// Files an incoming voice message as played, here or on another device,
    /// and tells the interface when that is news.
    pub(super) fn store_played(&self, chat: &str, id: &str) {
        match self.archive.mark_played(chat, id) {
            Ok(true) => self.emit_message(chat, id),
            Ok(false) => {}
            Err(error) => log::warn!("could not store a played voice message: {error}"),
        }
    }

    pub(super) fn apply_history_reaction(
        &mut self,
        chat: &str,
        reaction: HistoryReaction,
        secrets: &HashMap<String, Vec<u8>>,
    ) {
        let sender = if reaction.from_me {
            self.me()
        } else {
            reaction
                .sender
                .as_deref()
                .map(|sender| self.canonical_str(sender))
                .unwrap_or_else(|| chat.to_owned())
        };
        let reaction = WaitingReaction::new(
            chat,
            &reaction.target,
            &sender,
            reaction.from_me,
            reaction.body,
            reaction.sent_at,
        );
        self.file_reaction(reaction, Some(secrets));
    }

    pub(super) fn decrypt_enc_reaction(
        &self,
        chat: &str,
        target: &str,
        reactor: &str,
        payload: &[u8],
        iv: &[u8],
        secrets: Option<&HashMap<String, Vec<u8>>>,
    ) -> Option<String> {
        let parent = self.archive.message(chat, target).ok().flatten()?;
        let secret = secrets
            .and_then(|secrets| secrets.get(target).cloned())
            .or_else(|| {
                self.archive
                    .poll_key(chat, target)
                    .ok()
                    .flatten()
                    .map(|(_, secret)| secret)
            })
            .or_else(|| {
                self.archive
                    .raw(chat, target)
                    .ok()
                    .flatten()
                    .as_deref()
                    .and_then(message_secret_from_raw)
            })?;
        let secret = whatsapp_rust::MessageSecret::try_from(secret).ok()?;
        let parent_jid = Self::jid_of(&parent.sender)?;
        let reactor_jid = Self::jid_of(reactor)?;
        let fallback_parent = self.alt_jid(&parent_jid);
        let fallback_reactor = self.alt_jid(&reactor_jid);
        let inner = decrypt_secret_encrypted_with_fallback(
            payload,
            iv,
            &secret,
            SecretEncKind::EncReaction,
            target,
            &parent_jid,
            &reactor_jid,
            fallback_parent.as_ref(),
            fallback_reactor.as_ref(),
        )
        .ok()?;
        let reaction = inner.reaction_message.as_option()?;
        Some(
            reaction_emoji(reaction.text.as_deref(), reaction.grouping_key.as_deref())
                .unwrap_or_default(),
        )
    }

    pub(super) fn react(&mut self, chat: ChatId, id: String, emoji: String) {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            return;
        };
        let Ok(Some(target)) = self.archive.message(&chat, &id) else {
            return;
        };
        let me = self.me();
        let before = target
            .reactions
            .iter()
            .find(|reaction| reaction.sender == me)
            .map(|reaction| reaction.emoji.clone())
            .unwrap_or_default();
        // Shown at once, and taken back if WhatsApp never gets it.
        self.file_own_reaction(&chat, &id, &emoji);
        // One send at a time per message, so they arrive in order: a change
        // made meanwhile waits, and only the latest of them goes out.
        let key = (chat.clone(), id.clone());
        if let Some(sending) = self.reactions_sending.get_mut(&key) {
            sending.next = Some(emoji);
            return;
        }
        self.reactions_sending.insert(
            key,
            SendingReaction {
                confirmed: before,
                sending: emoji.clone(),
                next: None,
            },
        );
        self.send_reaction(client, jid, chat, target, emoji);
    }

    /// Files our own reaction to a message, or its removal, and shows it.
    pub(super) fn file_own_reaction(&self, chat: &str, id: &str, emoji: &str) {
        let me = self.me();
        if let Ok(Some(updated)) = self.archive.set_reaction(chat, id, &me, true, emoji) {
            self.emit(Event::MessageUpdated(Box::new(updated)));
        }
    }

    pub(super) fn send_reaction(
        &self,
        client: Arc<Client>,
        jid: Jid,
        chat: ChatId,
        target: Message,
        emoji: String,
    ) {
        let session = self.account_session;
        let commands = self.commands.clone();
        let id = target.id;
        let key = {
            let mut proto = wa::MessageKey::default();
            proto.remote_jid = Some(chat.clone());
            proto.from_me = Some(target.from_me);
            proto.id = Some(id.clone());
            proto.participant = (jid.is_group() && !target.from_me).then_some(target.sender);
            proto
        };
        tokio::spawn(async move {
            let succeeded = client.send_reaction_raw(jid, key, &emoji).await.is_ok();
            if !succeeded {
                log::warn!("could not send a reaction");
            }
            let _ = commands.send(Command::ReactionSent {
                session,
                chat,
                message: id,
                succeeded,
            });
        });
    }

    /// WhatsApp took our reaction or did not. The latest change made while it
    /// was on its way goes out next; with none left, a reaction that failed
    /// gives way to the last one WhatsApp has.
    pub(super) fn reaction_sent(&mut self, chat: ChatId, message: String, succeeded: bool) {
        let key = (chat.clone(), message.clone());
        let Some(mut reaction) = self.reactions_sending.remove(&key) else {
            return;
        };
        if succeeded {
            reaction.confirmed = std::mem::take(&mut reaction.sending);
        }
        let shown = match reaction.next.take() {
            Some(next) if next != reaction.confirmed => {
                if let (Some(client), Some(jid), Ok(Some(target))) = (
                    self.client.clone(),
                    Self::jid_of(&chat),
                    self.archive.message(&chat, &message),
                ) {
                    reaction.sending = next.clone();
                    self.reactions_sending.insert(key, reaction);
                    self.send_reaction(client, jid, chat, target, next);
                    return;
                }
                next
            }
            // Changed back to what WhatsApp already has.
            Some(_) => return,
            None if succeeded => return,
            None => reaction.sending,
        };
        // A reaction made on the phone meanwhile is newer than ours.
        let me = self.me();
        let Ok(Some(target)) = self.archive.message(&chat, &message) else {
            return;
        };
        let current = target
            .reactions
            .iter()
            .find(|reaction| reaction.sender == me)
            .map_or("", |reaction| reaction.emoji.as_str());
        if current == shown {
            self.file_own_reaction(&chat, &message, &reaction.confirmed);
        }
        // Only an announcement needs its original's secret; other chats get
        // the plain failure.
        let announcement = matches!(
            self.archive.chat(&chat),
            Ok(Some(chat)) if chat.is_group() && !chat.can_send()
        );
        self.emit(Event::Error(if announcement {
            crate::i18n::gettext(
                self.locale,
                "Could not send the reaction. If this is an old announcement, choose Reload earlier messages on a newer message and try again.",
            )
        } else {
            crate::i18n::gettext(self.locale, "Could not send the reaction.")
        }
        .into_owned()));
    }
}
