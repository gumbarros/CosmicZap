//! Message edits, in and out.

use super::*;

/// Message edits sent from here.
#[derive(Default)]
pub(super) struct Edits {
    /// The newest edit sent from here and the newest one applied, per
    /// message. The archive changes only when WhatsApp accepts an edit.
    pub(super) latest: HashMap<(ChatId, String), EditGenerations>,
    pub(super) sequence: u64,
}

impl Worker {
    /// Files an edit's own id under the message it edited, applying the
    /// receipts that arrived before the two were known to be one. The message
    /// may be an old one from history, so this never gives it an audience.
    pub(super) fn record_edit_id(&mut self, chat: &str, edit: &str, id: &str) {
        match self.archive.record_edit_id(chat, edit, id) {
            Ok(true) => self.apply_waiting_receipts(chat, id),
            Ok(false) => {}
            Err(error) => log::warn!("could not keep an edit's id: {error}"),
        }
    }

    /// Opens an edit history carries encrypted (#582) with the secret of the
    /// message it edits: from this chunk, the archive, or the history entry
    /// itself. Only the author edits a message, so the author is both the
    /// original's sender and the editor, by phone number or privacy id.
    /// Returns the edited body and the secret that opened it.
    pub(super) fn open_history_edit(
        &self,
        chat: &str,
        target: &str,
        sender: Option<&str>,
        from_me: bool,
        edit: &SealedEdit,
        secrets: &HashMap<String, Vec<u8>>,
    ) -> Option<(wa::Message, Vec<u8>)> {
        let (author, fallback) = if from_me {
            let pn = self.own.pn.as_deref().and_then(Self::jid_of);
            let lid = self.own.lid.as_deref().and_then(Self::jid_of);
            match (pn, lid) {
                (Some(pn), lid) => (pn, lid),
                (None, Some(lid)) => (lid, None),
                (None, None) => return None,
            }
        } else {
            let author = Self::jid_of(sender.unwrap_or(chat))?;
            let fallback = self.alt_jid(&author);
            (author, fallback)
        };
        let archived = self
            .archive
            .raw(chat, target)
            .ok()
            .flatten()
            .as_deref()
            .and_then(message_secret_from_raw);
        let mut tried: Vec<&[u8]> = Vec::new();
        for secret in [
            secrets.get(target).map(Vec::as_slice),
            archived.as_deref(),
            edit.entry_secret.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let Ok(key) = whatsapp_rust::MessageSecret::try_from(secret) else {
                continue;
            };
            if tried.contains(&secret) {
                continue;
            }
            tried.push(secret);
            let Ok(inner) = decrypt_secret_encrypted_with_fallback(
                &edit.payload,
                &edit.iv,
                &key,
                SecretEncKind::MessageEdit,
                target,
                &author,
                &author,
                fallback.as_ref(),
                fallback.as_ref(),
            ) else {
                continue;
            };
            let body = inner
                .protocol_message
                .into_option()?
                .edited_message
                .into_option()?;
            return Some((body, secret.to_vec()));
        }
        None
    }

    /// Sends an edited body without notifying everyone for an existing mention.
    /// The interface already shows the new text; the archive takes it only
    /// once WhatsApp accepts the edit, and a refusal puts the original back.
    pub(super) fn edit_text(
        &mut self,
        chat: ChatId,
        id: String,
        text: String,
        mentions: Vec<String>,
    ) {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            self.emit_message(&chat, &id);
            return;
        };
        let (message, content, mention_rows) =
            match self.prepare_text_edit(&chat, &id, text, mentions) {
                Ok(prepared) => prepared,
                Err(_) => {
                    self.emit(Event::Error(
                        crate::i18n::gettext(self.locale, "Could not prepare the message edit")
                            .into_owned(),
                    ));
                    self.emit_message(&chat, &id);
                    return;
                }
            };
        let generation = self.begin_edit(&chat, &id);
        let commands = self.commands.clone();
        let session = self.account_session;
        let locale = self.locale;

        tokio::spawn(async move {
            let accepted = client
                .edit_message_raw(
                    jid,
                    id.clone(),
                    message,
                    whatsapp_rust::EditOptions::default(),
                )
                .await
                .map(|sent| {
                    let _ = commands.send(Command::EditSent {
                        chat: chat.clone(),
                        id: id.clone(),
                        edit: sent.message_id.to_string(),
                        session,
                    });
                    (content, mention_rows)
                })
                .map_err(|error| {
                    crate::i18n::gettext(locale, "Could not send the edit: {error}")
                        .replace("{error}", &error.to_string())
                });
            let _ = commands.send(Command::EditSettled {
                chat,
                id,
                generation,
                accepted,
            });
        });
    }

    /// Numbers an edit about to be sent, the newest for its message.
    pub(super) fn begin_edit(&mut self, chat: &str, id: &str) -> u64 {
        self.edits.sequence += 1;
        self.edits
            .latest
            .entry((chat.to_owned(), id.to_owned()))
            .or_default()
            .sent = self.edits.sequence;
        self.edits.sequence
    }

    /// Builds the outgoing edit, and the content and mentions the archive
    /// takes once WhatsApp accepts it. A repeated everyone mention is
    /// suppressed only in the outbound payload.
    pub(super) fn prepare_text_edit(
        &mut self,
        chat: &ChatId,
        id: &str,
        text: String,
        mut mentions: Vec<String>,
    ) -> crate::archive::Result<(wa::Message, Content, Vec<MentionRef>)> {
        let already_mentioned_everyone = self
            .archive
            .message(chat, id)?
            .is_some_and(|message| message.mentions.iter().any(crate::mentions::is_everyone));
        if self.wants_mention_all(chat, &text) {
            crate::mentions::push_everyone_id(&mut mentions);
        }
        let content = Content::text(text.clone());
        let mention_rows = self.mentions_of(&mentions);
        if already_mentioned_everyone {
            mentions.retain(|id| id != crate::mentions::ALL_ID);
        }
        let mut message = outgoing_text(text, None, &mentions);
        self.apply_ephemeral(chat, &mut message);
        Ok((message, content, mention_rows))
    }

    /// Applies an accepted edit unless a newer one was applied already or the
    /// phone changed the message since. A refusal of the newest edit puts the
    /// archived text, which is what WhatsApp has, back in the bubble.
    pub(super) fn edit_settled(
        &mut self,
        chat: ChatId,
        id: String,
        generation: u64,
        accepted: Result<(Content, Vec<MentionRef>), String>,
    ) {
        let edits = self.edits.latest.get_mut(&(chat.clone(), id.clone()));
        match (accepted, edits) {
            (Ok((content, mentions)), Some(edits)) if generation > edits.applied => {
                edits.applied = generation;
                let old = self.archive.message(&chat, &id).ok().flatten();
                if let Ok(true) = self
                    .archive
                    .set_edited_content(&chat, &id, &content, &mentions)
                {
                    self.emit_message(&chat, &id);
                    self.emit_chat(&chat);
                    self.media_changed(&chat, old.as_ref().map(|old| &old.content), Some(&content));
                }
            }
            // Superseded, unlinked, or the phone edited or revoked it since.
            (Ok(_), _) => {}
            (Err(error), edits) => {
                // A newer edit still on its way settles the bubble itself.
                let newest = edits.is_some_and(|edits| edits.sent == generation);
                self.emit(Event::Error(error));
                if newest {
                    self.emit_message(&chat, &id);
                }
            }
        }
    }
}
