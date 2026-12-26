//! Forwards messages, one destination after another.

use super::*;

impl Worker {
    /// Says how many chats these messages may go to at once.
    pub(super) fn emit_forward_limit(&mut self, from_chat: ChatId, messages: Vec<String>) {
        let limit = self.forward_limit(&from_chat, &messages);
        self.emit(Event::ForwardLimit {
            from_chat,
            messages,
            limit,
        });
    }
}

/// A queued forward: where it goes, the protobuf, and its disappearing timer.
pub(super) type ForwardJob = (ChatId, Jid, wa::Message, Option<u32>);

/// Pure queue behind a serial forward. `T` is one job's payload.
pub(super) struct ForwardQueue<T> {
    pub(super) remaining: VecDeque<(String, T)>,
    pub(super) current: Option<String>,
}

pub(super) enum ForwardStep<T> {
    /// The ack belongs to something else.
    Ignore,
    Next {
        id: String,
        payload: T,
    },
    Finished,
}

impl<T> ForwardQueue<T> {
    pub(super) fn new() -> Self {
        Self {
            remaining: VecDeque::new(),
            current: None,
        }
    }

    /// Queues a batch and returns the job to start now, when the queue is idle.
    /// A batch that arrives while one runs waits behind it, in order.
    pub(super) fn push(&mut self, jobs: Vec<(String, T)>) -> Option<(String, T)> {
        let mut jobs = jobs.into_iter();
        if self.current.is_some() {
            self.remaining.extend(jobs);
            return None;
        }
        let (id, payload) = jobs.next()?;
        self.current = Some(id.clone());
        self.remaining.extend(jobs);
        Some((id, payload))
    }

    pub(super) fn ack(&mut self, id: &str) -> ForwardStep<T> {
        if self.current.as_deref() != Some(id) {
            return ForwardStep::Ignore;
        }
        match self.remaining.pop_front() {
            Some((next, payload)) => {
                self.current = Some(next.clone());
                ForwardStep::Next { id: next, payload }
            }
            None => {
                self.current = None;
                ForwardStep::Finished
            }
        }
    }
}

// --- free helpers ----------------------------------------------------------

/// Prepares `original` for another chat. Audio and Lottie stickers keep their
/// body, with its reply and forwarding state, inside a wrapper whatsapp-rust
/// does not look into, so the body is prepared in there: otherwise the message
/// a sticker replied to went along to the other chat.
pub(super) fn outgoing_forward(
    original: &wa::Message,
    expiration: Option<u32>,
    own: bool,
) -> (wa::Message, Option<u32>) {
    let base = original.base_message();
    if !base.sticker_message.is_set() && sticker_of(base).is_some() {
        let mut message = base.prepare_for_forward();
        let mut expires = None;
        for wrapper in [
            message.lottie_sticker_message.as_option_mut(),
            message.audio_sticker_message.as_option_mut(),
        ] {
            if let Some(body) = wrapper.and_then(|wrapper| wrapper.message.as_option_mut()) {
                (*body, expires) = forwarded_body(body, expiration, own);
            }
        }
        return (message, expires);
    }
    forwarded_body(base, expiration, own)
}

/// [`outgoing_forward`] for a message without a wrapper around it.
pub(super) fn forwarded_body(
    body: &wa::Message,
    expiration: Option<u32>,
    own: bool,
) -> (wa::Message, Option<u32>) {
    let mut message = body.prepare_for_forward();
    if let Some(mut context) = context_of(&message).cloned() {
        // A forward belongs to the destination chat. The library retains the
        // source timer, including when the destination has no timer at all.
        context.expiration = None;
        context.ephemeral_setting_timestamp = None;
        context.ephemeral_shared_secret = None;
        // A forward keeps the visible `@all` and drops the notify bit, so the
        // destination chat is not mentioned. Other bits stay.
        silence_everyone(&mut context);
        if own {
            context.is_forwarded = None;
            context.forwarding_score = None;
        }
        message.set_context_info(context);
    }
    let expiration = apply_ephemeral_expiration(&mut message, expiration);
    (message, expiration)
}

/// Spells out the mentions in an outgoing forward's text or caption.
pub(super) fn spell_out_body(message: &mut wa::Message, names: &[(String, String)]) {
    if names.is_empty() {
        return;
    }
    let spell = |text: &mut Option<String>| {
        if let Some(text) = text.as_mut() {
            *text = crate::mentions::spell_out(text, names);
        }
    };
    spell(&mut message.conversation);
    if let Some(text) = message.extended_text_message.as_option_mut() {
        spell(&mut text.text);
    }
    if let Some(image) = message.image_message.as_option_mut() {
        spell(&mut image.caption);
    }
    for video in [
        message.video_message.as_option_mut(),
        message.ptv_message.as_option_mut(),
    ]
    .into_iter()
    .flatten()
    {
        spell(&mut video.caption);
    }
    if let Some(document) = message.document_message.as_option_mut() {
        spell(&mut document.caption);
    }
}

/// Spells out the mentions in our stored copy of a forward, as sent.
pub(super) fn spell_out_content(content: &mut Content, names: &[(String, String)]) {
    if names.is_empty() {
        return;
    }
    match content {
        Content::Text { text, .. } => *text = crate::mentions::spell_out(text, names),
        Content::Image {
            caption: Some(caption),
            ..
        }
        | Content::Video {
            caption: Some(caption),
            ..
        }
        | Content::Document {
            caption: Some(caption),
            ..
        } => *caption = crate::mentions::spell_out(caption, names),
        _ => {}
    }
}

pub(super) fn forwarded_row(
    mut source: Message,
    chat: ChatId,
    sender: String,
    id: String,
    timestamp: i64,
    mentions: Vec<MentionRef>,
    thumbnail: Option<Vec<u8>>,
) -> Message {
    source.id = id;
    source.chat = chat;
    source.sender = sender;
    source.sender_name = None;
    source.from_me = true;
    source.timestamp = timestamp;
    source.status = Delivery::Pending;
    source.delivered_at = None;
    source.read_at = None;
    source.quoted = None;
    source.reactions.clear();
    source.edited = false;
    source.mentions = mentions;
    source.forwarded = true;
    source.thumbnail = thumbnail;
    source
}

impl Worker {
    /// How many chats these archived messages may go to at once. The
    /// forwarding score lives in the raw protobuf, so messages archived before
    /// the limit existed are judged the same way.
    pub(super) fn forward_limit(&self, from_chat: &str, messages: &[String]) -> usize {
        crate::model::forward_limit(messages.iter().any(|id| {
            self.archive
                .raw(from_chat, id)
                .ok()
                .flatten()
                .and_then(|raw| wa::Message::decode_from_slice(&raw).ok())
                .is_some_and(|message| frequently_forwarded(message.base_message()))
        }))
    }

    /// Forwards a batch to each recipient in turn, or refuses all of it when
    /// it names more chats than WhatsApp allows for these messages.
    pub(super) fn forward_to_chats(
        &mut self,
        from_chat: ChatId,
        messages: Vec<String>,
        to_chats: Vec<ChatId>,
    ) {
        let limit = self.forward_limit(&from_chat, &messages);
        if to_chats.len() > limit {
            let locale = self.locale;
            self.emit(Event::Error(if limit == 1 {
                crate::i18n::gettext(
                    locale,
                    "Messages forwarded many times can be forwarded to only one chat",
                )
                .into_owned()
            } else {
                crate::i18n::gettext(
                    locale,
                    "Messages can be forwarded to up to {limit} chats at once",
                )
                .replace("{limit}", &limit.to_string())
            }));
            return;
        }
        for to_chat in to_chats {
            self.forward_messages(from_chat.clone(), messages.clone(), to_chat);
        }
    }

    /// Prepares archived copies and queues each destination behind active sends.
    pub(super) fn forward_messages(
        &mut self,
        from_chat: ChatId,
        messages: Vec<String>,
        to_chat: ChatId,
    ) {
        let Some(client) = self.connected_client() else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            return;
        };
        let Some(jid) = Self::jid_of(&to_chat) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            return;
        };
        let jobs: Vec<_> = messages
            .iter()
            .filter_map(|message| {
                self.forward_job(&from_chat, message, &to_chat)
                    .map(|(id, message, expiration)| {
                        (id, (to_chat.clone(), jid.clone(), message, expiration))
                    })
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let first = match self.forward_queue.as_mut() {
            Some(queue) => queue.push(jobs),
            None => {
                let mut queue = ForwardQueue::new();
                let first = queue.push(jobs);
                self.forward_queue = Some(queue);
                first
            }
        };
        let Some((id, (to_chat, jid, message, expiration))) = first else {
            // A batch is already going: these follow it, in order.
            return;
        };
        tokio::spawn(send_outgoing(
            client,
            self.commands.clone(),
            to_chat,
            jid,
            id,
            message,
            expiration,
            None,
        ));
    }

    /// Starts the next queued forward once `id` reports its first tick, or its
    /// failure. An ack that is not the running job's is ignored.
    pub(super) fn advance_serial_forward(&mut self, id: &str) {
        let Some((id, job)) = self.next_writable_forward(id) else {
            return;
        };
        let Some(client) = self.client.clone() else {
            // The link went away; the rest of the batch cannot be sent.
            let mut failed = vec![(job.0, id)];
            failed.extend(self.take_queued_forwards());
            self.fail_forwards(failed);
            return;
        };
        let (to_chat, jid, message, expiration) = job;
        tokio::spawn(send_outgoing(
            client,
            self.commands.clone(),
            to_chat,
            jid,
            id,
            message,
            expiration,
            None,
        ));
    }

    /// Rechecks the current privacy and chat state at the worker's send boundary.
    pub(super) fn destination_writable(&self, chat: &str) -> bool {
        self.privacy.ready
            && !self.blocklist.contains(&self.canonical_str(chat))
            && match self.archive.chat(chat) {
                Ok(Some(chat)) => chat.can_send(),
                Ok(None) => ChatKind::from_id(chat) != ChatKind::Broadcast,
                Err(_) => false,
            }
    }

    /// A locked chat accepts messages written in it, but never a forward:
    /// the picker does not list it, so one aimed there was locked meanwhile.
    pub(super) fn forward_writable(&self, chat: &str) -> bool {
        self.destination_writable(chat)
            && !matches!(self.archive.chat(chat), Ok(Some(chat)) if chat.locked)
    }

    /// Skips destinations that became unwritable while waiting, marking their
    /// pending rows failed and continuing with the next authorized destination.
    pub(super) fn next_writable_forward(
        &mut self,
        completed: &str,
    ) -> Option<(String, ForwardJob)> {
        let mut completed = completed.to_owned();
        let mut reported_read_only = false;
        loop {
            let next = self.forward_queue.as_mut()?.ack(&completed);
            let (id, job) = match next {
                ForwardStep::Ignore => return None,
                ForwardStep::Next { id, payload } => (id, payload),
                ForwardStep::Finished => {
                    self.forward_queue = None;
                    return None;
                }
            };
            if self.forward_writable(&job.0) {
                return Some((id, job));
            }
            // Never sent, so never acked.
            self.awaiting_ack.remove(&id);
            let _ = self
                .archive
                .set_status(&job.0, &id, Delivery::Failed, crate::util::now());
            self.emit_message(&job.0, &id);
            self.emit_chat(&job.0);
            if !reported_read_only {
                self.emit(Event::Error(
                    crate::i18n::gettext(
                        self.locale,
                        "This conversation is read-only in CosmicZap",
                    )
                    .into_owned(),
                ));
                reported_read_only = true;
            }
            completed = id;
        }
    }

    /// Drops a batch whose session ended. Its queued messages are already in
    /// the archive as pending, and nothing resends pending messages, so they
    /// are marked failed rather than left waiting forever. The running send
    /// still reports for itself.
    pub(super) fn abandon_forwards(&mut self) {
        let queued = self.take_queued_forwards();
        self.fail_forwards(queued);
    }

    /// Empties the forward queue, returning the chat and id of each job that
    /// had not started.
    pub(super) fn take_queued_forwards(&mut self) -> Vec<(ChatId, String)> {
        self.forward_queue
            .take()
            .map(|queue| {
                queue
                    .remaining
                    .into_iter()
                    .map(|(id, (chat, ..))| (chat, id))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn fail_forwards(&mut self, messages: Vec<(ChatId, String)>) {
        if messages.is_empty() {
            return;
        }
        let at = crate::util::now();
        let mut chats = HashSet::new();
        for (chat, id) in &messages {
            let _ = self.archive.set_status(chat, id, Delivery::Failed, at);
            self.emit_message(chat, id);
            chats.insert(chat.clone());
        }
        for chat in &chats {
            self.emit_chat(chat);
        }
        self.emit(Event::Error(
            crate::i18n::gettext(
                self.locale,
                "Not connected to WhatsApp: the rest of the forwarded messages were not sent",
            )
            .into_owned(),
        ));
    }

    /// Prepares one forwarded message: its stored row and the outgoing
    /// protobuf. `None` when it cannot be forwarded, reported to the user.
    pub(super) fn forward_job(
        &mut self,
        from_chat: &ChatId,
        message_id: &str,
        to_chat: &ChatId,
    ) -> Option<(String, wa::Message, Option<u32>)> {
        let Ok(Some(source)) = self.archive.message(from_chat, message_id) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "This message is not stored on this computer")
                    .into_owned(),
            ));
            return None;
        };
        if matches!(
            source.content,
            Content::Revoked
                | Content::Unsupported { .. }
                | Content::GroupInvitation { .. }
                | Content::PhoneOnly { .. }
                | Content::Poll { .. }
                | Content::Interactive { .. }
                | Content::DisappearingTimer { .. }
        ) || source.unsent_media()
        {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "This message cannot be forwarded").into_owned(),
            ));
            return None;
        }
        let Ok(Some(raw)) = self.archive.raw(from_chat, message_id) else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "The original message data is not available to forward",
                )
                .into_owned(),
            ));
            return None;
        };
        let Ok(original) = wa::Message::decode_from_slice(&raw) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "The original message data could not be read")
                    .into_owned(),
            ));
            return None;
        };
        // whatsapp-rust owns the forwarding rules: unwrap transient wrappers,
        // strip quote chains and secrets, and retain reusable media metadata.
        // Our own words are not marked forwarded, as on the phone, unless
        // they were a forward to begin with.
        let own = source.from_me && !original.base_message().is_forwarded();
        let (mut message, expiration) =
            outgoing_forward(&original, self.ephemeral_expiration(to_chat), own);
        // The forward goes without the people it mentions, so nobody is
        // tagged again; their tokens become names, in it and in our copy, or
        // both would show a bare number or privacy id (#1048).
        let names = self.forward_mention_names(original.base_message());
        spell_out_body(&mut message, &names);
        let mut source = source;
        spell_out_content(&mut source.content, &names);
        let client = self.client.clone()?;
        let id = client.generate_message_id().into_string();
        let mentions = self.mentions_of(&recorded_mention_ids(&message));
        let thumbnail = thumbnail_of(&message).or_else(|| source.thumbnail.clone());
        let mut row = forwarded_row(
            source,
            to_chat.clone(),
            self.me(),
            id.clone(),
            crate::util::now(),
            mentions,
            thumbnail,
        );
        row.forwarded = !own;
        self.store_message(row, Some(message.encode_to_vec()), None);
        Some((id, message, expiration))
    }
}
