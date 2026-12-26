//! Starred messages.

use super::*;

impl Worker {
    /// Stars or unstars one message for every linked device.
    pub(super) fn next_star_generation(&mut self, chat: &str, id: &str) -> u64 {
        let slot = self
            .star_generation
            .entry((chat.to_owned(), id.to_owned()))
            .or_insert(0);
        *slot = slot.wrapping_add(1);
        *slot
    }

    pub(super) fn set_star(&mut self, chat: ChatId, id: String, starred: bool) {
        let generation = self.next_star_generation(&chat, &id);
        let session = self.star_session;
        let commands = self.commands.clone();
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            // The batch counts every attempt, so a refusal it never heard
            // about would leave its toast open. Report it like any other.
            let _ = commands.send(Command::Starred {
                chat,
                message: id,
                starred,
                generation,
                session,
                result: Err(
                    crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
                ),
            });
            return;
        };
        let Ok(Some(target)) = self.archive.message(&chat, &id) else {
            let _ = commands.send(Command::Starred {
                chat,
                message: id,
                starred,
                generation,
                session,
                result: Err(crate::i18n::gettext(
                    self.locale,
                    "This message is not on this computer",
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
            let actions = client.chat_actions();
            let target = whatsapp_rust::MessageId::new(&id).and_then(|message_id| {
                whatsapp_rust::MessageRef::new(&jid, message_id, participant.as_ref(), from_me)
            });
            let result = match target {
                Ok(target) if starred => actions
                    .star_message(&target)
                    .await
                    .map_err(|error| error.to_string()),
                Ok(target) => actions
                    .unstar_message(&target)
                    .await
                    .map_err(|error| error.to_string()),
                // Only an empty id or a group message without its author fails here.
                Err(error) => Err(error.to_string()),
            };
            let _ = commands.send(Command::Starred {
                chat,
                message: id,
                starred,
                generation,
                session,
                result,
            });
        });
    }

    /// A star or unstar made on the phone, or on another linked device.
    pub(super) fn star_update(&mut self, update: &wa_events::StarUpdate) {
        let chat = self.canonical(&update.chat_jid);
        let id = update.message_id.clone();
        let starred = update.action.starred.unwrap_or(false);
        let at = update.timestamp.as_secs();
        // An older event loses to the stored time and must not cancel a
        // request that is still in flight. Only a row that actually changed
        // retires that request.
        match self
            .archive
            .set_star(&chat, &id, starred, at, update.from_full_sync)
        {
            Ok(true) => {
                self.next_star_generation(&chat, &id);
                self.emit(Event::StarChanged {
                    chat,
                    message: id,
                    starred,
                    local: false,
                });
            }
            Ok(false) => {}
            Err(error) => log::warn!("could not store a star from the phone: {error}"),
        }
    }

    /// Hands the starred list to the interface.
    pub(super) fn emit_starred(&self) {
        match self.archive.starred(STARRED_LIMIT) {
            Ok(list) => self.emit(Event::StarredList(list)),
            Err(error) => self.emit(Event::Error(error.to_string())),
        }
    }
}
