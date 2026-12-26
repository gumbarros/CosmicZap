//! Pinned messages.

use super::*;

impl Worker {
    /// Pins or unpins one message for everyone in the chat.
    /// The archive is written only once WhatsApp answers, so a request that
    /// never reaches the phone leaves nothing behind.
    pub(super) fn next_pin_generation(&mut self, chat: &str, id: &str) -> u64 {
        let slot = self
            .pin_generation
            .entry((chat.to_owned(), id.to_owned()))
            .or_insert(0);
        *slot = slot.wrapping_add(1);
        *slot
    }

    pub(super) fn set_pin(
        &mut self,
        chat: ChatId,
        id: String,
        duration: Option<crate::model::PinDuration>,
    ) {
        let pinned = duration.is_some();
        let generation = self.next_pin_generation(&chat, &id);
        let session = self.stars.session;
        let commands = self.commands.clone();
        let now = crate::util::now();
        let expires_at = duration.map_or(0, |d| now.saturating_add(d.secs()));
        if pinned && self.archive.pin_full(&chat, &id, now).unwrap_or(true) {
            self.emit(Event::Error(
                "This chat already has three pinned messages".to_owned(),
            ));
            return;
        }
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            let _ = commands.send(Command::MessagePinned {
                chat,
                message: id,
                duration,
                at: now,
                generation,
                session,
                expires_at,
                result: Err(
                    crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
                ),
            });
            return;
        };
        let Ok(Some(target)) = self.archive.message(&chat, &id) else {
            let _ = commands.send(Command::MessagePinned {
                chat,
                message: id,
                duration,
                at: now,
                generation,
                session,
                expires_at,
                result: Err(crate::i18n::gettext(
                    self.locale,
                    "This message is not stored on this computer",
                )
                .into_owned()),
            });
            return;
        };
        let from_me = target.from_me;
        let participant = (jid.is_group() && !from_me)
            .then(|| target.sender.clone())
            .and_then(|sender| Self::jid_of(&sender));
        tokio::spawn(async move {
            let target = whatsapp_rust::MessageId::new(&id).and_then(|message_id| {
                whatsapp_rust::MessageRef::new(&jid, message_id, participant.as_ref(), from_me)
            });
            let result = match target {
                Ok(target) => match duration {
                    Some(duration) => client
                        .pin_message(&target, wire_pin_duration(duration))
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    None => client
                        .unpin_message(&target)
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                },
                // Only an empty id or a group message without its author fails here.
                Err(error) => Err(error.to_string()),
            };
            let _ = commands.send(Command::MessagePinned {
                chat,
                message: id,
                duration,
                at: now,
                generation,
                session,
                expires_at,
                result,
            });
        });
    }

    /// Stores a pin or an unpin that arrived as a message of its own, from
    /// this account's other device or from anyone in the chat.
    pub(super) fn ingest_pin(
        &mut self,
        chat: &str,
        pin: &wa::message::PinInChatMessage,
        base: &wa::Message,
        at: i64,
        sender: &str,
        from_me: bool,
    ) {
        let duration = base
            .message_context_info
            .as_option()
            .and_then(|context| context.message_add_on_duration_in_secs)
            .unwrap_or(0);
        let Some((id, pinned, duration)) = pin_action(pin, duration) else {
            return;
        };
        self.next_pin_generation(chat, &id);
        let by = crate::archive::Pinner {
            by_me: from_me,
            sender: sender.to_owned(),
        };
        let written = if pinned {
            let secs = if duration == 0 {
                PIN_SECS
            } else {
                i64::from(duration)
            };
            self.archive
                .pin_from(chat, &id, at, at.saturating_add(secs), &by)
        } else {
            // The notice names whoever made it, so an unpin keeps it too.
            self.archive.set_pin(chat, &id, false, at, 0, &by)
        };
        match written {
            Ok(true) => self.emit_pins(chat),
            Ok(false) => {}
            Err(error) => self.emit(Event::Error(error.to_string())),
        }
    }

    /// Hands one chat's active pins to the interface.
    pub(super) fn emit_pins(&self, chat: &str) {
        match self.archive.chat_pins(chat, crate::util::now()) {
            Ok(items) => self.emit(Event::Pins {
                chat: chat.to_owned(),
                items,
            }),
            Err(error) => self.emit(Event::Error(error.to_string())),
        }
    }
}
