//! Pages of messages and search results for the interface.

use super::*;

impl Worker {
    /// Refreshes stored quote ids and names with current mappings.
    pub(super) fn polish(&self, message: &mut Message) {
        self.polish_poll(message);
        if let Some(quoted) = message.quoted.as_mut() {
            if let Some(chat) = quoted.chat.as_mut() {
                *chat = self.canonical_str(chat);
            }
            let sender = self.canonical_str(&quoted.sender);
            // A currently known name replaces a stale label even when the
            // canonical id did not change; an unresolvable one keeps what
            // the archive already has.
            if let Some(name) = self.name_for(&sender) {
                quoted.sender_name = Some(name);
            }
            quoted.sender = sender;
            quoted.summary = self.pn_tokens(&quoted.summary);
            quoted.mentions =
                self.quote_mentions(&quoted.summary, std::mem::take(&mut quoted.mentions));
        }
        for mention in &mut message.mentions {
            mention.id = self.canonical_str(&mention.id);
        }
    }

    pub(super) fn load_chat(&mut self, chat: ChatId, before: Option<super::super::PageKey>) {
        self.send_page(&chat, before.clone());
        if before.is_none()
            && let Ok(ids) = self.archive.starred_ids(&chat)
        {
            self.emit(Event::Stars {
                chat: chat.clone(),
                ids: ids.into_iter().collect(),
            });
        }
        if before.is_none() {
            self.emit_pins(&chat);
        }
        if before.is_none() && ChatKind::from_id(&chat) == ChatKind::Group {
            // Force group metadata when opening a group.
            self.request_group_info(&chat, false);
        }
        if before.is_none() && ChatKind::from_id(&chat) == ChatKind::Direct && chat != self.me() {
            self.subscribe_presence(chat);
        }
    }

    /// How many in-chat matches the pane lists. One more is asked for, so a
    /// full page can be told apart from a truncated one.
    pub(super) const CHAT_SEARCH_LIMIT: usize = 80;

    /// Answers the info panel with a chat's media, documents and links, or
    /// with why they could not be listed. A listing asked for while private
    /// content is withheld waits, as a transcript page does, so the panel is
    /// answered once content is shown instead of waiting forever.
    pub(super) fn load_chat_media(&mut self, chat: ChatId, request: u64) {
        use crate::model::{ChatMedia, MEDIA_LIST_LIMIT};
        if self.withhold(WithheldPage::Media(chat.clone(), request)) {
            return;
        }
        let result = match self.archive.media_docs_links(&chat, MEDIA_LIST_LIMIT + 1) {
            Ok(mut rows) => {
                for row in &mut rows {
                    self.polish(row);
                }
                Ok(ChatMedia::collect(chat, rows, MEDIA_LIST_LIMIT))
            }
            Err(error) => {
                log::warn!("could not list a chat's media: {error}");
                Err(error.to_string())
            }
        };
        self.emit(Event::ChatShared { request, result });
    }

    /// Answers the in-chat search with its matches.
    pub(super) fn search_chat_messages(
        &mut self,
        chat: ChatId,
        query: String,
        from: Option<i64>,
        until: Option<i64>,
    ) {
        match self.archive.search_chat_messages(
            &chat,
            &query,
            from,
            until,
            Self::CHAT_SEARCH_LIMIT + 1,
        ) {
            Ok(mut messages) => {
                // The extra row is not shown: it is how the pane learns the
                // archive held more, so it can say the list was cut.
                let truncated = messages.len() > Self::CHAT_SEARCH_LIMIT;
                messages.truncate(Self::CHAT_SEARCH_LIMIT);
                for message in &mut messages {
                    self.polish(message);
                }
                self.emit(Event::ChatHits {
                    chat,
                    query,
                    from,
                    until,
                    messages,
                    truncated,
                });
            }
            Err(error) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not search: {error}")
                    .replace("{error}", &error.to_string()),
            )),
        }
    }

    /// Loads archived messages needed to scroll to a quote.
    pub(super) fn search_messages(&mut self, query: String) {
        match self.archive.search_messages(&query, 50) {
            Ok(mut messages) => {
                for message in &mut messages {
                    self.polish(message);
                }
                self.emit(Event::SearchHits { query, messages });
            }
            Err(error) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not search: {error}")
                    .replace("{error}", &error.to_string()),
            )),
        }
    }

    /// Sends a page of the archive, the newest one or the one before `before`.
    pub(super) fn send_page(&mut self, chat: &ChatId, before: Option<super::super::PageKey>) {
        if self.withhold(WithheldPage::Page(chat.clone(), before.clone())) {
            return;
        }
        match self.archive.messages(
            chat,
            before.as_ref().map(|(time, id)| (*time, id.as_str())),
            PAGE + 1,
        ) {
            Ok(mut messages) => {
                let complete = messages.len() <= PAGE;
                if !complete {
                    messages.remove(0);
                }
                for message in &mut messages {
                    self.polish(message);
                }
                self.emit(Event::Messages {
                    chat: chat.clone(),
                    messages,
                    older: before.is_some(),
                    complete,
                });
            }
            Err(error) => self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not read the chat: {error}")
                    .replace("{error}", &error.to_string()),
            )),
        }
    }

    /// Keeps a transcript read for later while private content is withheld.
    /// Its answer would be dropped, and the interface, having asked once,
    /// would wait for it forever: a chat opened then stayed empty until a new
    /// message arrived (#180).
    pub(super) fn withhold(&mut self, page: WithheldPage) -> bool {
        if self.privacy.ready {
            return false;
        }
        if !self.withheld_pages.contains(&page) {
            self.withheld_pages.push(page);
        }
        true
    }

    pub(super) fn load_until(&mut self, chat: ChatId, id: String, before: super::super::PageKey) {
        if self.withhold(WithheldPage::Until(
            chat.clone(),
            id.clone(),
            before.clone(),
        )) {
            return;
        }
        let Ok(Some(target)) = self.archive.message(&chat, &id) else {
            self.emit(Event::HistoryUnavailable {
                chat: chat.clone(),
                error: crate::i18n::gettext(
                    self.locale,
                    "This message is not stored on this computer",
                )
                .into_owned(),
            });
            return;
        };
        match self
            .archive
            .messages_range(&chat, target.timestamp, (before.0, &before.1), 2000)
        {
            Ok(mut messages) => {
                for message in &mut messages {
                    self.polish(message);
                }
                self.emit(Event::Messages {
                    chat,
                    messages,
                    older: true,
                    complete: false,
                });
            }
            // As for a message not stored: the chat stops waiting for older
            // history, and the replied-message jump (G) waiting on this
            // request hears why.
            Err(error) => self.emit(Event::HistoryUnavailable {
                chat,
                error: crate::i18n::gettext(self.locale, "Could not read the chat: {error}")
                    .replace("{error}", &error.to_string()),
            }),
        }
    }
}
