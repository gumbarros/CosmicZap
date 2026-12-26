//! Chat rows and the events that refresh them.

use super::*;

impl Worker {
    /// Stores the open chat's unsent text, or clears it when empty.
    pub(super) fn save_draft(&mut self, chat: ChatId, text: String) {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs() as i64)
            .unwrap_or_default();
        if let Err(error) = self.archive.set_draft(&chat, &text, at) {
            eprintln!("draft not stored: {error}");
        }
    }

    /// Creates the row of a chat opened here, with the default message timer when it is new.
    pub(super) fn open_chat_row(&mut self, chat: ChatId, name: String) {
        let is_new = self.archive.chat(&chat).ok().flatten().is_none();
        if let Err(error) = self.archive.ensure_chat(&chat, &name) {
            log::warn!("could not create the chat: {error}");
        } else if is_new
            && ChatKind::from_id(&chat) == ChatKind::Direct
            && let Some(expiration) = self.default_ephemeral_expiration()
        {
            let timestamp = self
                .archive
                .meta("default_ephemeral_setting_timestamp")
                .ok()
                .flatten()
                .and_then(|value| value.parse().ok())
                .unwrap_or_default();
            let _ = self.archive.set_ephemeral(&chat, expiration, timestamp);
        }
    }
}

impl Worker {
    pub(super) fn emit_chats(&mut self) {
        self.emit_chats_mapped(None);
    }

    pub(super) fn emit_chats_mapped(&mut self, mapping: Option<(ChatId, ChatId)>) {
        match self.archive.chats() {
            Ok(mut chats) => {
                // Early preference sync can create an empty privacy-id row.
                // Once mapped, its preferences live on the canonical chat.
                chats.retain(|chat| chat.last.is_some() || self.canonical_str(&chat.id) == chat.id);
                for chat in &mut chats {
                    self.polish_chat(chat);
                }
                self.prefetch.set_chats(&chats);
                self.emit(match mapping {
                    Some((from, to)) => Event::BlocklistMapped {
                        from,
                        to,
                        chats,
                        state: self.blocklist.clone(),
                    },
                    None => Event::Chats(chats),
                });
                self.emit_labels();
                self.emit_communities();
                self.emit(Event::Drafts(self.archive.drafts().unwrap_or_default()));
            }
            Err(error) => log::warn!("could not list chats: {error}"),
        }
    }

    pub(super) fn emit_chat(&self, id: &str) {
        match self.archive.chat(id) {
            Ok(Some(mut chat)) => {
                if chat.locked {
                    self.cancel_chat_export_for(id);
                }
                self.polish_chat(&mut chat);
                self.emit(Event::ChatUpdated(Box::new(chat)));
            }
            _ => self.cancel_chat_export_for(id),
        }
    }

    /// Hands the chat's viewer album to the interface, centred on `around`
    /// when the viewer opened on a message rather than on the newest page.
    pub(super) fn emit_chat_media(&mut self, chat: ChatId, around: Option<String>) {
        let page = match around.as_deref() {
            Some(message) => {
                self.archive
                    .gallery_around(&chat, message, crate::archive::GALLERY_PAGE)
            }
            None => self
                .archive
                .gallery_media(&chat, crate::archive::GALLERY_PAGE),
        };
        match page {
            Ok(items) => self.emit(Event::ChatMedia {
                chat,
                around,
                items,
            }),
            Err(error) => self.emit(Event::Error(error.to_string())),
        }
    }

    /// Resolves phone numbers in chat-row previews.
    pub(super) fn polish_chat(&self, chat: &mut Chat) {
        if let Some(last) = chat.last.as_mut() {
            last.summary = self.pn_tokens(&last.summary);
            last.full = self.pn_tokens(&last.full);
        }
        chat.labels = self.archive.chat_labels(&chat.id).unwrap_or_default();
        if chat.is_group() && chat.unread > 0 {
            let ours: Vec<&str> = [self.own.pn.as_deref(), self.own.lid.as_deref()]
                .into_iter()
                .flatten()
                .collect();
            chat.unread_mention = self
                .archive
                .unread_mention(&chat.id, chat.unread, &ours)
                .unwrap_or_default();
        }
    }

    pub(super) fn emit_message(&self, chat: &str, id: &str) {
        if let Ok(Some(mut message)) = self.archive.message(chat, id) {
            self.polish(&mut message);
            self.emit(Event::MessageUpdated(Box::new(message)));
        }
    }

    /// Tells the interface that what the info panel lists for `chat` may
    /// have changed, when a message went from or to a picture, a video, a
    /// document or a linked text.
    pub(super) fn media_changed(&self, chat: &str, old: Option<&Content>, new: Option<&Content>) {
        if old.is_some_and(Content::listable) || new.is_some_and(Content::listable) {
            self.emit(Event::ChatSharedChanged(chat.to_owned()));
        }
    }

    /// Mutes synced for channels we no longer follow used to file them as
    /// empty conversations, which the list could only name "Unknown". Once the
    /// server has listed the followed ones, drop the others that never held a
    /// message, as the phone does not show them either. No removal barrier
    /// is kept, so following one again later brings its history back.
    pub(super) fn drop_unfollowed_empty_channels(&mut self, followed: &[(String, String)]) {
        let Ok(chats) = self.archive.chats() else {
            return;
        };
        for chat in chats {
            if !chat.is_channel()
                || chat.last.is_some()
                || chat.last_activity != 0
                || followed.iter().any(|(id, _)| *id == chat.id)
            {
                continue;
            }
            if self
                .archive
                .delete_chat(&chat.id)
                .is_ok_and(|removed| removed.existed)
            {
                self.cancel_archive(&chat.id);
                self.emit(Event::ChatRemoved { chat: chat.id });
            }
        }
    }

    /// Replaces a fallback chat name when a better one is known.
    pub(super) fn refresh_chat_name(&mut self, id: &str) {
        let Ok(Some(chat)) = self.archive.chat(id) else {
            return;
        };
        if keeps_its_name(&chat) {
            return;
        }
        let name = self.chat_name(id, None);
        if name != chat.name {
            let _ = self.archive.rename_chat(id, &name);
            self.emit_chat(id);
        }
    }

    pub(super) fn ensure_chat(&mut self, id: &str, push_name: Option<&str>) {
        match self.archive.chat(id) {
            Ok(Some(chat)) => {
                if !keeps_its_name(&chat) {
                    let name = self.chat_name(id, push_name);
                    if name != chat.name {
                        let _ = self.archive.rename_chat(id, &name);
                    }
                }
            }
            Ok(None) => {
                let name = self.chat_name(id, push_name);
                if self.archive.ensure_chat(id, &name).is_err() {
                    log::warn!("could not create a chat");
                }
                if crate::model::is_bot(id) {
                    self.ask_bot_names_for(vec![id.to_owned()]);
                }
            }
            Err(_error) => log::warn!("could not read a chat"),
        }
        if ChatKind::from_id(id) == ChatKind::Group {
            self.request_group_info(id, false);
        }
    }
}

impl Worker {
    /// Takes over the server's mute of each followed channel.
    pub(super) fn channel_mutes_listed(&mut self, mutes: Vec<(String, bool)>) {
        for (chat, muted) in mutes {
            let Ok(Some(known)) = self.archive.chat(&chat) else {
                continue;
            };
            // Mirror the phone's channel Mute without echoing it back.
            if muted != known.muted(crate::util::now()) {
                let _ = self.archive.set_muted(&chat, muted.then_some(0));
                self.emit_chat(&chat);
            }
        }
    }

    /// Takes over the server's name of each followed channel.
    pub(super) fn channel_names_listed(&mut self, generation: u64, names: Vec<(String, String)>) {
        if generation != self.channel_list_generation {
            return;
        }
        self.drop_unfollowed_empty_channels(&names);
        for (chat, name) in names {
            if name.trim().is_empty() {
                continue;
            }
            let Ok(Some(known)) = self.archive.chat(&chat) else {
                continue;
            };
            if name != known.name {
                let _ = self.archive.rename_chat(&chat, &name);
                self.emit_chat(&chat);
            }
        }
    }
}
