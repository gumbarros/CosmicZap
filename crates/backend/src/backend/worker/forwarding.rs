//! Forwards messages, one destination after another.

use super::*;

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
