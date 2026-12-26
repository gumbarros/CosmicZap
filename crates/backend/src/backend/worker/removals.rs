//! Deletes and revokes messages, and removes or empties chats.

use super::*;

impl Worker {
    /// Applies the outcome of deleting a message for this account.
    pub(super) fn message_deleted_for_me(
        &mut self,
        generation: u64,
        chat: ChatId,
        id: String,
        outcome: MessageRemovalOutcome,
    ) {
        if generation != self.privacy.generation {
            return;
        }
        self.message_removals_in_flight
            .remove(&(chat.clone(), id.clone()));
        match outcome {
            MessageRemovalOutcome::Accepted => {
                self.delete_message_here(&chat, &id);
            }
            MessageRemovalOutcome::Uncertain => self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Could not confirm the deletion. It will be retried after reconnecting",
                )
                .into_owned(),
            )),
        }
    }
}

/// What a deletion did to this account's copy of a message, for the log.
#[derive(Debug, PartialEq)]
pub(super) enum RemovalHere {
    /// A copy was removed; `revoked` when it already read "This message was
    /// deleted".
    Removed { revoked: bool },
    /// No copy of that message was here.
    NotFound,
    /// The deletion could not be saved or applied.
    Failed,
}

/// A failed attempt cannot settle any earlier attempt whose reply was lost.
pub(super) fn message_removal_outcome(
    result: Result<(), whatsapp_rust::AppStateError>,
) -> MessageRemovalOutcome {
    match result {
        Ok(()) => MessageRemovalOutcome::Accepted,
        Err(_) => MessageRemovalOutcome::Uncertain,
    }
}

/// Normalizes WhatsApp timestamps to seconds.
/// Where a deleted or cleared chat ends: the last message the deleting device
/// knew about, or the moment of the action when it sent no message range.
pub(super) fn removal_point(last_message: Option<i64>, action: i64) -> i64 {
    last_message
        .filter(|timestamp| *timestamp > 0)
        .map_or(action, seconds)
}

/// The newest row the archive holds for a chat: the point the phone is asked to
/// clear or delete through. Its range carries that time and no message id, so a
/// timer notice's own time is as good as a message's, and running to it keeps
/// nothing CosmicZap filed for itself behind. An archive that cannot be read
/// yields no boundary at all, because a guessed one would clear the phone past
/// messages this device never saw, and the dialog would say both sides matched.
pub(super) fn clear_boundary(read: crate::archive::Result<Vec<Message>>) -> Option<i64> {
    read.ok().map(|page| {
        page.last()
            .map_or_else(crate::util::now, |message| message.timestamp)
    })
}

impl Worker {
    /// Marks a message deleted for everyone and removes the cached files
    /// only it used; false when the archive has no such message.
    pub(super) fn revoke_here(&self, chat: &str, id: &str) -> bool {
        let files = self
            .archive
            .files_only_in(&[chat.to_owned()], id)
            .unwrap_or_else(|error| {
                // Keeping the files is the safe side: another message may use them.
                log::warn!("could not list a revoked message's cached files: {error}");
                Vec::new()
            });
        let revoked = matches!(
            self.archive.set_content(chat, id, &Content::Revoked, false),
            Ok(true)
        );
        if revoked {
            self.drop_cached_media(&files);
        }
        revoked
    }

    /// Deletes attachment files that belonged to a removed chat or message.
    /// Only the app's own media cache is touched; anything the user saved
    /// elsewhere stays where it is. Inside an open archive batch the files
    /// wait for it to commit (`close_batch`).
    pub(super) fn drop_cached_media(&self, paths: &[std::path::PathBuf]) {
        if self.archive.in_batch() {
            self.cache_drops_after_commit
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .extend_from_slice(paths);
            return;
        }
        let Ok(cache) = self.dirs.media_cache_dir().canonicalize() else {
            return;
        };
        for path in paths {
            let Ok(path) = path.canonicalize() else {
                continue;
            };
            if !path.starts_with(&cache) {
                continue;
            }
            if let Err(error) = std::fs::remove_file(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove a cached attachment");
            }
        }
    }

    /// Deletes a chat and stops everything that could still bring it back.
    pub(super) fn remove_chat(&mut self, chat: &str, through: i64, delete_media: bool) {
        // A group we left would otherwise keep being asked for metadata and
        // log a 403 or 404 for every attempt.
        self.group_info.queue.retain(|id| id != chat);
        self.group_info.retry.retain(|(_, id)| id != chat);
        self.group_info.requested.remove(chat);
        self.group_info.tries.remove(chat);
        self.cancel_chat_export_for(chat);
        match self.archive.remove_chat_through(chat, through, true) {
            Ok(removed) => {
                self.older.pending.remove(chat);
                self.older.late.retain(|late| late.chat != chat);
                self.prefetch.forget_chat(chat);
                if delete_media {
                    self.drop_cached_media(&removed.media);
                }
                if removed.existed {
                    if self.archive.chat(chat).ok().flatten().is_none() {
                        self.cancel_archive(chat);
                        log::info!("chat removal: deleted cached chat");
                        self.emit(Event::ChatRemoved {
                            chat: chat.to_owned(),
                        });
                    } else {
                        log::info!("chat removal: retained messages newer than deletion boundary");
                        self.emit(Event::ChatCleared {
                            chat: chat.to_owned(),
                            through,
                            delete_starred: true,
                            kept_starred: false,
                        });
                        self.emit_chat(chat);
                        // The older pictures, documents and links went with
                        // the deletion; a full removal closes the panel
                        // through `ChatRemoved` instead.
                        self.emit(Event::ChatSharedChanged(chat.to_owned()));
                    }
                } else {
                    log::info!("chat removal: no matching cached chat");
                }
            }
            Err(_error) => log::warn!("could not delete a chat"),
        }
    }

    /// Empties a chat through `through`; false when the archive could not.
    pub(super) fn empty_chat(
        &mut self,
        chat: &str,
        through: i64,
        delete_media: bool,
        delete_starred: bool,
    ) -> bool {
        self.cancel_chat_export_for(chat);
        match self
            .archive
            .clear_chat_through(chat, through, delete_starred)
        {
            Ok(removed) => {
                self.older.pending.remove(chat);
                self.older.late.retain(|late| late.chat != chat);
                self.prefetch.forget_chat(chat);
                if delete_media {
                    self.drop_cached_media(&removed.media);
                }
                if removed.existed {
                    self.emit(Event::ChatCleared {
                        chat: chat.to_owned(),
                        through,
                        delete_starred,
                        kept_starred: removed.kept_starred,
                    });
                    self.emit_chat(chat);
                    self.emit(Event::ChatSharedChanged(chat.to_owned()));
                }
                true
            }
            Err(_error) => {
                log::warn!("could not clear a chat");
                false
            }
        }
    }

    /// Whether a message predates the deletion or clear of its chat.
    pub(super) fn predates_removal(&self, chat: &str, timestamp: i64) -> bool {
        self.archive
            .removal_point(chat)
            .ok()
            .flatten()
            .is_some_and(|through| timestamp <= through)
    }

    /// Blocks a deleted message's replay, failing closed if the barrier cannot be read.
    pub(super) fn message_was_removed(&self, chat: &str, id: &str) -> bool {
        match self.archive.message_removed(chat, id) {
            Ok(removed) => removed,
            Err(_) => {
                log::warn!("could not check a message's deletion state");
                true
            }
        }
    }

    /// Whether the chat would not keep this message: it was deleted, or its
    /// chat was cleared past it.
    pub(super) fn removed_from_chat(&self, chat: &str, id: &str, timestamp: i64) -> bool {
        self.predates_removal(chat, timestamp) || self.message_was_removed(chat, id)
    }

    /// Sends the account deletion through whatsapp-rust before removing our copy.
    pub(super) fn delete_message_for_me(&mut self, chat: ChatId, id: String) {
        if self.message_removal_in_flight(&chat, &id) {
            return;
        }
        match self.archive.message_removed(&chat, &id) {
            Ok(true) => {
                self.delete_message_here(&chat, &id);
                return;
            }
            Ok(false) => {}
            Err(_) => {
                self.emit(Event::Error(
                    crate::i18n::gettext(
                        self.locale,
                        "Could not read the message's deletion state",
                    )
                    .into_owned(),
                ));
                return;
            }
        }
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Connect to WhatsApp to delete this message")
                    .into_owned(),
            ));
            return;
        };
        let message = match self.archive.message(&chat, &id) {
            Ok(Some(message)) => message,
            Ok(None) => {
                if self.archive.cancel_message_removal(&chat, &id).is_err() {
                    self.emit(Event::Error(
                        crate::i18n::gettext(self.locale, "Could not clear the pending deletion")
                            .into_owned(),
                    ));
                }
                return;
            }
            Err(_) => {
                self.emit(Event::Error(
                    crate::i18n::gettext(self.locale, "Could not read the message to delete")
                        .into_owned(),
                ));
                return;
            }
        };
        let participant = if jid.is_group() && !message.from_me {
            let Some(sender) = Self::jid_of(&message.sender) else {
                self.emit(Event::Error(
                    crate::i18n::gettext(self.locale, "Could not identify the message to delete")
                        .into_owned(),
                ));
                return;
            };
            Some(sender)
        } else {
            None
        };
        let Some(account) = self.own.pn.as_deref() else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Could not identify the account for this deletion",
                )
                .into_owned(),
            ));
            return;
        };
        if self
            .archive
            .queue_message_removal(account, &chat, &id)
            .is_err()
        {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not save the pending deletion")
                    .into_owned(),
            ));
            return;
        }
        let generation = self.privacy.generation;
        self.message_removals_in_flight
            .insert((chat.clone(), id.clone()));
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let target = whatsapp_rust::MessageId::new(&id).and_then(|message_id| {
                whatsapp_rust::MessageRef::new(
                    &jid,
                    message_id,
                    participant.as_ref(),
                    message.from_me,
                )
            });
            let outcome = match target {
                Ok(target) => message_removal_outcome(
                    client
                        .chat_actions()
                        .delete_message_for_me(&target, true, Some(message.timestamp))
                        .await,
                ),
                // Only an empty id or a group message without its author
                // fails here; it stays pending like an unconfirmed request.
                Err(_) => MessageRemovalOutcome::Uncertain,
            };
            let _ = commands.send(Command::MessageDeletedForMe {
                generation,
                chat,
                id,
                outcome,
            });
        });
    }

    /// Retries interrupted deletions after reconnect without relying on redelivery.
    pub(super) fn retry_message_removals(&mut self) {
        self.retry_confirmed_message_removals();
        let Some(account) = self.own.pn.as_deref() else {
            return;
        };
        match self.archive.pending_message_removals(account) {
            Ok(pending) => {
                for (chat, id) in pending {
                    self.delete_message_for_me(chat, id);
                }
            }
            Err(_) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not recover pending deletions")
                    .into_owned(),
            )),
        }
    }

    /// Replays accepted work locally even offline, without relying on redelivery.
    pub(super) fn retry_confirmed_message_removals(&mut self) {
        let Some(account) = self.own.pn.as_deref() else {
            return;
        };
        match self.archive.confirmed_message_removals(account) {
            Ok(pending) => {
                for (chat, id) in pending {
                    self.delete_message_here(&chat, &id);
                }
            }
            Err(_) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not recover confirmed deletions")
                    .into_owned(),
            )),
        }
    }

    /// Whether the user asked to delete this message: its deletion is under
    /// way, or waits to be retried after an unconfirmed attempt. Fails closed
    /// if the queue cannot be read.
    pub(super) fn removal_requested(&self, chat: &str, id: &str) -> bool {
        if self.message_removal_in_flight(chat, id) {
            return true;
        }
        let Some(account) = self.own.pn.as_deref() else {
            return false;
        };
        let canonical = self.canonical_str(chat);
        match self.archive.pending_message_removals(account) {
            Ok(queued) => queued.iter().any(|(queued_chat, message)| {
                message == id && self.canonical_str(queued_chat) == canonical
            }),
            Err(_) => {
                log::warn!("could not check a message's pending deletion");
                true
            }
        }
    }

    /// Mapping can change while an attempt is running, but it is still one message.
    pub(super) fn message_removal_in_flight(&self, chat: &str, id: &str) -> bool {
        let canonical = self.canonical_str(chat);
        self.message_removals_in_flight
            .iter()
            .any(|(active, message)| message == id && self.canonical_str(active) == canonical)
    }

    /// Persists an accepted deletion and wakes the UI, including for unseen messages.
    pub(super) fn delete_message_here(&mut self, chat: &str, id: &str) -> RemovalHere {
        let canonical = self.canonical_str(chat);
        let mut aliases = vec![chat.to_owned(), canonical.clone()];
        if let Some(pn) = canonical.strip_suffix("@s.whatsapp.net") {
            aliases.extend(
                self.lid_to_pn
                    .iter()
                    .filter(|(_, mapped)| mapped.as_str() == pn)
                    .map(|(lid, _)| format!("{lid}@lid")),
            );
        }
        aliases.sort_unstable();
        aliases.dedup();
        let account = self.own.pn.clone().or_else(|| {
            self.client
                .as_ref()
                .and_then(|client| client.pn())
                .map(|jid| jid.to_non_ad_string())
        });
        let Some(account) = account else {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Could not identify the account for the confirmed deletion",
                )
                .into_owned(),
            ));
            return RemovalHere::Failed;
        };
        if self
            .archive
            .confirm_message_removal(&account, &aliases, id)
            .is_err()
        {
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Could not save the confirmed deletion for local recovery",
                )
                .into_owned(),
            ));
            return RemovalHere::Failed;
        }
        // Whether the info panel listed it, and whether it was already deleted
        // for everyone, read before the row goes.
        let mut listed = false;
        let mut revoked = false;
        for alias in &aliases {
            if let Ok(Some(old)) = self.archive.message(alias, id) {
                listed |= old.content.listable();
                revoked |= matches!(old.content, Content::Revoked);
            }
        }
        let files = self
            .archive
            .files_only_in(&aliases, id)
            .unwrap_or_else(|error| {
                // Keeping the files is the safe side: another message may use them.
                log::warn!("could not list a deleted message's cached files: {error}");
                Vec::new()
            });
        match self.archive.delete_message_aliases(&aliases, id) {
            Ok(found) => {
                self.drop_cached_media(&files);
                for chat in aliases {
                    self.emit(Event::MessageDeleted {
                        chat: chat.clone(),
                        id: id.to_owned(),
                    });
                    self.emit_chat(&chat);
                    if listed {
                        self.emit(Event::ChatSharedChanged(chat));
                    }
                }
                if found {
                    RemovalHere::Removed { revoked }
                } else {
                    RemovalHere::NotFound
                }
            }
            Err(_) => {
                self.emit(Event::Error(crate::i18n::gettext(self.locale, "WhatsApp accepted the deletion, but CosmicZap could not remove its copy. Local cleanup is saved for restart or reconnect").into_owned()));
                RemovalHere::Failed
            }
        }
    }

    pub(super) fn revoke(&mut self, chat: ChatId, id: String) {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            return;
        };
        let old = self.archive.message(&chat, &id).ok().flatten();
        // A member's message goes as an admin revoke naming its sender; the
        // server refuses it unless we administer the group.
        let admin_sender = match old.as_ref().filter(|old| old.admin_revocable()) {
            Some(old) => match Self::jid_of(&old.sender) {
                // The privacy id this worker learned for the member, which
                // the library may not know (history imports teach only us).
                Some(sender) => {
                    let known_lid = self.known_lid(&sender);
                    Some((sender, known_lid))
                }
                None => {
                    self.emit(Event::Error(
                        crate::i18n::gettext(
                            self.locale,
                            "Could not delete the message for everyone: {error}",
                        )
                        .replace("{error}", "unknown sender"),
                    ));
                    return;
                }
            },
            None => None,
        };
        let (files, restore) = self.start_revoke(&chat, &id);
        let commands = self.commands.clone();
        let locale = self.locale;
        tokio::spawn(async move {
            let kind = match admin_sender {
                Some((sender, known_lid)) => original_participant(&client, &jid, sender, known_lid)
                    .await
                    .map(|original_sender| RevokeType::Admin { original_sender }),
                None => Ok(RevokeType::Sender),
            };
            let sent = match kind {
                Ok(kind) => client
                    .revoke_message_raw(jid, id.clone(), kind)
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            let command = match sent {
                Ok(_) => Command::RevokeAccepted { chat, id, files },
                Err(error) => Command::RevokeFailed {
                    chat,
                    id,
                    restore,
                    error: crate::i18n::gettext(
                        locale,
                        "Could not delete the message for everyone: {error}",
                    )
                    .replace("{error}", &error),
                },
            };
            let _ = commands.send(command);
        });
    }

    /// Shows our own message deleted for everyone at once, but keeps its
    /// files and original protobuf until WhatsApp accepts the revoke. Returns
    /// the cached files only it used and the content to put back should the
    /// send fail.
    pub(super) fn start_revoke(
        &self,
        chat: &str,
        id: &str,
    ) -> (Vec<std::path::PathBuf>, Option<(Content, bool)>) {
        let old = self.archive.message(chat, id).ok().flatten();
        let files = self
            .archive
            .files_only_in(&[chat.to_owned()], id)
            .unwrap_or_else(|error| {
                // Keeping the files is the safe side: another message may use them.
                log::warn!("could not list a revoked message's cached files: {error}");
                Vec::new()
            });
        if let Ok(true) = self.archive.mark_revoking(chat, id) {
            self.emit_message(chat, id);
            self.emit_chat(chat);
            self.media_changed(chat, old.as_ref().map(|old| &old.content), None);
        }
        let restore = old
            .filter(|old| !matches!(old.content, Content::Revoked))
            .map(|old| (old.content, old.edited));
        (files, restore)
    }

    /// WhatsApp accepted our revoke: what the message kept for a retry goes.
    pub(super) fn revoke_accepted(&self, chat: &str, id: &str, files: Vec<std::path::PathBuf>) {
        match self.archive.forget_revoked(chat, id) {
            Ok(true) => {
                // A forward made here since may have come to use a file.
                let files: Vec<_> = files
                    .into_iter()
                    .filter(|file| matches!(self.archive.file_in_use(file), Ok(false)))
                    .collect();
                self.drop_cached_media(&files);
                // Its pin went with it.
                self.emit_chat(chat);
            }
            Ok(false) => {}
            Err(error) => log::warn!("could not clear a revoked message's original: {error}"),
        }
    }

    /// WhatsApp refused our revoke: the message comes back as it was.
    pub(super) fn revoke_failed(
        &self,
        chat: &str,
        id: &str,
        restore: Option<(Content, bool)>,
        error: String,
    ) {
        let still_revoking = self
            .archive
            .message(chat, id)
            .ok()
            .flatten()
            .is_some_and(|row| matches!(row.content, Content::Revoked));
        if let Some((content, edited)) = restore
            && still_revoking
            && let Ok(true) = self.archive.set_content(chat, id, &content, edited)
        {
            self.emit_message(chat, id);
            self.emit_chat(chat);
            self.media_changed(chat, None, Some(&content));
            // The interface dropped this message's star when the deletion
            // started; the message is back, so its stars are sent again.
            if let Ok(ids) = self.archive.starred_ids(chat) {
                let starred = ids.contains(id);
                self.emit(Event::Stars {
                    chat: chat.to_owned(),
                    ids: ids.into_iter().collect(),
                });
                // The open starred list dropped its row too.
                if starred {
                    self.emit_starred();
                }
            }
        }
        self.emit(Event::Error(error));
    }
}

impl Worker {
    /// Asks the phone to delete a chat.
    pub(super) fn delete_chat(&self, chat: ChatId) {
        // The phone deletes first. Deleting here while offline would
        // leave the chat on the phone, and the next sync would bring
        // it back despite the dialog saying it was deleted there too.
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Connect to WhatsApp to delete this chat")
                    .into_owned(),
            ));
            return;
        };
        let Some(through) = clear_boundary(self.archive.messages(&chat, None, 1)) else {
            log::warn!("could not read the boundary of a chat to delete");
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Could not read this chat's messages. Try again",
                )
                .into_owned(),
            ));
            return;
        };
        let session = self.account_session;
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let deleted = client
                .chat_actions()
                .delete_chat(
                    &jid,
                    true,
                    Some(whatsapp_rust::message_range(through, None, Vec::new())),
                )
                .await
                .is_ok();
            let _ = commands.send(Command::ChatDeleted {
                session,
                chat,
                deleted,
                through,
            });
        });
    }

    /// Deletes a chat here once the phone deleted it.
    pub(super) fn chat_deleted(&mut self, chat: ChatId, deleted: bool, through: i64) {
        if deleted {
            self.remove_chat(&chat, through, true);
        } else {
            log::warn!("the phone did not delete a chat");
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "The phone did not delete this chat. Try again when connected",
                )
                .into_owned(),
            ));
        }
    }

    /// Asks the phone to clear a chat's messages.
    pub(super) fn clear_chat(&self, chat: ChatId) {
        // The phone clears first, for the same reason it deletes
        // first: clearing here while offline would leave the messages
        // on the phone, and the next sync would bring them back
        // despite the dialog saying they were cleared there too.
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Connect to WhatsApp to clear this chat")
                    .into_owned(),
            ));
            return;
        };
        let Some(through) = clear_boundary(self.archive.messages(&chat, None, 1)) else {
            // Without the boundary this archive would be cleared through
            // a time it never agreed to, and the two sides would drift
            // while the dialog said they matched. Nothing is cleared
            // anywhere.
            log::warn!("could not read the boundary of a chat to clear");
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "Could not read this chat's messages. Try again",
                )
                .into_owned(),
            ));
            return;
        };
        let session = self.account_session;
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let cleared = client
                .chat_actions()
                .clear_chat_with_options(
                    &jid,
                    whatsapp_rust::ClearChatOptions::default()
                        .with_starred_messages(whatsapp_rust::StarredMessages::Keep)
                        .with_media(whatsapp_rust::MediaDeletion::Delete),
                    Some(whatsapp_rust::message_range(through, None, Vec::new())),
                )
                .await
                .is_ok();
            let _ = commands.send(Command::ChatCleared {
                session,
                chat,
                cleared,
                through,
            });
        });
    }

    /// Clears a chat's messages here once the phone cleared them.
    pub(super) fn chat_cleared(&mut self, chat: ChatId, cleared: bool, through: i64) {
        if cleared {
            if !self.empty_chat(&chat, through, true, false) {
                // The phone has cleared it; say so rather than leave
                // the messages here looking as if nothing happened.
                self.emit(Event::Error(
                    crate::i18n::gettext(
                        self.locale,
                        "The phone cleared this chat, but CosmicZap could not clear it here",
                    )
                    .into_owned(),
                ));
            }
        } else {
            log::warn!("the phone did not clear a chat");
            self.emit(Event::Error(
                crate::i18n::gettext(
                    self.locale,
                    "The phone did not clear this chat. Try again when connected",
                )
                .into_owned(),
            ));
        }
    }
}
