//! Older messages asked of the phone, one request at a time.

use super::*;

/// Requests to the phone for older messages.
#[derive(Default)]
pub(super) struct OlderHistory {
    /// Numbers phone-history requests, so a send result or a late answer is
    /// matched to the request it belongs to rather than to whichever request
    /// the chat has now.
    pub(super) serial: u64,
    /// Requests that timed out but whose answer may still arrive, oldest
    /// first and bounded. A late answer is matched to one of these instead of
    /// being taken for a newer request of the same chat.
    pub(super) late: VecDeque<LateOlder>,
    /// Whether an answer has carried the id of the request it answers. Until
    /// one has, an answer with an unknown id is still matched by its chat.
    pub(super) ids_match: bool,
    /// Pending phone-history requests by chat.
    pub(super) pending: HashMap<ChatId, OlderRequest>,
    /// Chats already told that the phone did not answer; cleared when the
    /// phone sends that chat's history or the link reconnects.
    pub(super) warned: HashSet<ChatId>,
    /// Whether the window shows the phone-silence warning. Any page from the
    /// phone takes it back, so it outlives `warned`'s resets.
    pub(super) silence_shown: bool,
}

/// Phone history-request timeout.
pub(super) const PHONE_PATIENCE: Duration = Duration::from_secs(30);

/// Phone history-request batch size.
pub(super) const PHONE_BATCH: i32 = 50;

/// `HistorySync.sync_type` for on-demand history responses.
pub(super) const ON_DEMAND: i32 = 6;

/// A phone-history request waiting for its chunk.
pub(super) struct OlderRequest {
    pub(super) asked: Instant,
    /// The oldest archived message when it was asked.
    pub(super) before: super::super::PageKey,
    /// Whether the reader asked by scrolling to the top. Only these report a
    /// phone that does not answer.
    pub(super) explicit: bool,
    /// Asked by the background prefetch: its answer fills the archive without
    /// moving the view or counting against the phone. A reader who asks for
    /// the same chat while it waits takes it over.
    pub(super) background: bool,
    /// Tells this request's send result from a later request's.
    pub(super) serial: u64,
    /// The id the request went out under, once the send returns. The phone's
    /// answer names it, which is how the answer is matched to the request.
    pub(super) request: Option<String>,
}

/// A request that timed out, kept in case its answer still arrives.
pub(super) struct LateOlder {
    pub(super) chat: ChatId,
    pub(super) serial: u64,
    pub(super) background: bool,
    pub(super) request: Option<String>,
}

/// How many timed-out requests are remembered for a late answer.
pub(super) const LATE_OLDER_LIMIT: usize = 32;

/// The request an on-demand history answer belongs to.
#[derive(Debug, PartialEq)]
pub(super) enum AnswerOwner {
    /// The chat's request still waiting.
    Pending,
    /// A request that timed out, by its place in `late`.
    Late(usize),
    /// No request here asked for it.
    Unclaimed,
}

impl Worker {
    /// Takes the phone-silence warning back, if it is showing. Every chat may
    /// warn again then: a chat warned before would otherwise stay quiet
    /// through a new silence while no warning is on screen.
    pub(super) fn retract_phone_silence(&mut self) {
        if std::mem::take(&mut self.older.silence_shown) {
            self.older.warned.clear();
            self.emit(Event::PhoneAnswered);
        }
    }

    /// Completes the requests an on-demand history chunk answers. `session`
    /// is the id of the request the phone says it is answering.
    pub(super) fn answer_older(
        &mut self,
        filed: Vec<(ChatId, usize, Option<bool>)>,
        session: Option<&str>,
    ) {
        // Any answer, even one with nothing older, shows the phone is online:
        // the warning that it may not be no longer holds for any chat.
        self.retract_phone_silence();
        for (chat, count, more_on_phone) in filed {
            let more = count > 0 && more_on_phone != Some(false);
            if count > 0 {
                // The phone answers for this chat again; a later silence is news.
                self.older.warned.remove(&chat);
            }
            match self.owner_of_answer(&chat, session) {
                AnswerOwner::Pending => {
                    let Some(request) = self.older.pending.remove(&chat) else {
                        continue;
                    };
                    if request.background {
                        // A background page fills the archive without moving
                        // the view. The app only learns that the archive holds
                        // more than it has paged.
                        self.prefetch.finish_history(&chat, more, Instant::now());
                        self.emit(Event::OlderFetched {
                            chat,
                            more,
                            silent: true,
                        });
                        continue;
                    }
                    let (before_time, before_id) = request.before;
                    match self
                        .archive
                        .messages(&chat, Some((before_time, &before_id)), 500)
                    {
                        Ok(mut messages) => {
                            log::info!("history reload: displaying rows={}", messages.len());
                            for message in &mut messages {
                                self.polish(message);
                            }
                            self.emit(Event::Messages {
                                chat: chat.clone(),
                                messages,
                                older: true,
                                complete: false,
                            })
                        }
                        Err(error) => log::warn!("could not read older messages: {error}"),
                    }
                    self.emit(Event::OlderFetched {
                        chat,
                        more,
                        silent: false,
                    });
                }
                AnswerOwner::Late(index) => {
                    // The answer to a request that already timed out is
                    // archived; tell the app to page again. A reader's
                    // request shows it, a background one stays quiet.
                    let late = self.older.late.remove(index);
                    let silent = late.as_ref().is_none_or(|late| late.background);
                    if late.is_some_and(|late| late.background) {
                        self.prefetch.answered_late(&chat);
                    }
                    self.emit(Event::OlderFetched { chat, more, silent });
                }
                AnswerOwner::Unclaimed => {
                    // Nobody here asked for this page (a poll's history
                    // request, or one from before a restart). It is archived
                    // all the same, so the app pages the archive again, but
                    // it is nobody's answer.
                    self.emit(Event::OlderFetched {
                        chat,
                        more,
                        silent: true,
                    });
                }
            }
        }
    }

    /// Which request an answer for `chat` belongs to. The phone names the
    /// request it answers, so an answer is matched by that id first: a late
    /// answer to a request that timed out is then never taken for a newer one
    /// of the same chat. Until an answer has been seen to carry a known id,
    /// an answer is matched by its chat, which is what the phone's ordering
    /// allows and what this worker did before ids were kept.
    pub(super) fn owner_of_answer(&mut self, chat: &str, session: Option<&str>) -> AnswerOwner {
        let pending = self.older.pending.get(chat);
        if let Some(id) = session {
            if pending.is_some_and(|request| request.request.as_deref() == Some(id)) {
                self.older.ids_match = true;
                return AnswerOwner::Pending;
            }
            if let Some(index) = self
                .older
                .late
                .iter()
                .position(|late| late.chat == chat && late.request.as_deref() == Some(id))
            {
                self.older.ids_match = true;
                return AnswerOwner::Late(index);
            }
            if self.older.ids_match {
                // The id is none of ours. Only a request whose send has not
                // returned yet has no id to compare, and may be this one.
                return if pending.is_some_and(|request| request.request.is_none()) {
                    AnswerOwner::Pending
                } else {
                    AnswerOwner::Unclaimed
                };
            }
        }
        if pending.is_some() {
            return AnswerOwner::Pending;
        }
        match self.older.late.iter().position(|late| late.chat == chat) {
            Some(index) => AnswerOwner::Late(index),
            None => AnswerOwner::Unclaimed,
        }
    }

    /// Remembers a request that timed out, in case its answer still comes.
    pub(super) fn remember_late(&mut self, chat: ChatId, request: OlderRequest) {
        if self.older.late.len() >= LATE_OLDER_LIMIT {
            self.older.late.pop_front();
        }
        self.older.late.push_back(LateOlder {
            chat,
            serial: request.serial,
            background: request.background,
            request: request.request,
        });
    }

    /// Times out unanswered phone-history requests.
    pub(super) fn expire_older_requests(&mut self) {
        let expired: Vec<ChatId> = self
            .older
            .pending
            .iter()
            .filter(|(_, request)| request.asked.elapsed() > PHONE_PATIENCE)
            .map(|(chat, _)| chat.clone())
            .collect();
        for chat in expired {
            let Some(request) = self.older.pending.remove(&chat) else {
                continue;
            };
            let (explicit, background) = (request.explicit, request.background);
            self.remember_late(chat.clone(), request);
            if background {
                // Only this chat backs off; the others keep the normal
                // background pace. Nothing is shown for the failed request.
                self.prefetch.timeout_history(&chat, Instant::now());
                self.emit(Event::OlderFetched {
                    chat,
                    more: true,
                    silent: true,
                });
                continue;
            }
            self.emit(Event::OlderFetched {
                chat: chat.clone(),
                more: true,
                silent: false,
            });
            // A phone often leaves an automatic request for a short or empty
            // chat unanswered when it has nothing to add, so only a request
            // the reader made reports the silence, once per chat; later
            // retries back off quietly.
            if explicit && self.older.warned.insert(chat) {
                log::info!("older history: no matching reply before timeout");
                self.older.silence_shown = true;
                self.emit(Event::PhoneSilent(
                    crate::i18n::gettext(
                        self.locale,
                        "Your phone did not send older messages. Check that it is online",
                    )
                    .into_owned(),
                ));
            }
        }
    }

    /// Asks the phone for messages before the archive's earliest one.
    /// `background` marks a prefetch request: it never moves the view and its
    /// failures stay quiet. Returns whether a request was sent.
    pub(super) fn fetch_older(&mut self, chat: ChatId, explicit: bool, background: bool) -> bool {
        if let Some(request) = self.older.pending.get_mut(&chat) {
            // The reader scrolled up while an automatic request was waiting.
            request.explicit |= explicit;
            if !background && request.background {
                // The reader takes the background request over: its answer
                // is the page they are waiting for, and it no longer counts
                // as the background's.
                request.background = false;
                self.prefetch.promote(&chat);
            }
            return false;
        }
        if self.archive.history_start(&chat).unwrap_or(false) {
            // The phone already said it has nothing older.
            if !background {
                self.emit(Event::OlderFetched {
                    chat,
                    more: false,
                    silent: false,
                });
            }
            return false;
        }
        // Chats without messages request history from the current time.
        let (id, from_me, timestamp) = match self.archive.oldest(&chat) {
            Ok(Some(oldest)) => (oldest.id, oldest.from_me, oldest.timestamp),
            _ => (String::new(), false, crate::util::now()),
        };
        self.request_history(chat, id, from_me, timestamp, explicit, background)
    }

    pub(super) fn reload_history(&mut self, chat: ChatId, message: String) {
        if let Some(request) = self.older.pending.get(&chat) {
            if !request.background {
                return;
            }
            // A background request is in the way of one the reader made.
            // It steps aside and its answer, if it comes, stays quiet.
            if let Some(request) = self.older.pending.remove(&chat) {
                self.prefetch.promote(&chat);
                self.remember_late(chat.clone(), request);
            }
        }
        let Ok(Some(anchor)) = self.archive.message(&chat, &message) else {
            self.emit(Event::OlderFetched {
                chat,
                more: true,
                silent: false,
            });
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "This message is no longer in the archive")
                    .into_owned(),
            ));
            return;
        };
        // This repairs gaps inside existing history, even when the phone has
        // already told us there is nothing before the start of the chat.
        self.older.warned.remove(&chat);
        self.request_history(
            chat,
            anchor.id,
            anchor.from_me,
            anchor.timestamp,
            true,
            false,
        );
    }

    pub(super) fn request_history(
        &mut self,
        chat: ChatId,
        id: String,
        from_me: bool,
        timestamp: i64,
        explicit: bool,
        background: bool,
    ) -> bool {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            // Offline requests retry after reconnection; the banner shows state.
            if !background {
                self.emit(Event::OlderFetched {
                    chat,
                    more: true,
                    silent: false,
                });
            }
            return false;
        };
        self.older.serial += 1;
        let serial = self.older.serial;
        self.older.pending.insert(
            chat.clone(),
            OlderRequest {
                asked: Instant::now(),
                before: (timestamp, id.clone()),
                explicit,
                background,
                serial,
                request: None,
            },
        );
        let commands = self.commands.clone();
        let locale = self.locale;

        tokio::spawn(async move {
            match client
                // Despite its `Ms` name, the protocol field takes Unix seconds.
                // https://github.com/tulir/whatsmeow/commit/54650307d891f89ab346a57953d316106caee371
                .fetch_message_history(&jid, &id, from_me, timestamp, PHONE_BATCH)
                .await
            {
                Ok(request) => {
                    let _ = commands.send(Command::OlderSent {
                        chat,
                        serial,
                        request,
                    });
                }
                Err(error) => {
                    log::warn!("could not request older messages");
                    let _ = commands.send(Command::OlderFailed {
                        chat,
                        serial,
                        error: crate::i18n::gettext(
                            locale,
                            "Could not request older messages from your phone: {error}",
                        )
                        .replace("{error}", &error.to_string()),
                    });
                }
            }
        });
        true
    }

    /// Records the id a history request went out under, so its answer can be
    /// matched to it.
    pub(super) fn older_sent(&mut self, chat: ChatId, serial: u64, request: String) {
        if let Some(pending) = self
            .older
            .pending
            .get_mut(&chat)
            .filter(|pending| pending.serial == serial)
        {
            pending.request = Some(request);
        } else if let Some(late) = self
            .older
            .late
            .iter_mut()
            .find(|late| late.serial == serial)
        {
            late.request = Some(request);
        }
    }

    /// A history request that could not be sent. Only the request it belongs
    /// to is finished: a newer request for the same chat keeps waiting.
    pub(super) fn older_failed(&mut self, chat: ChatId, serial: u64, error: String) {
        if !self
            .older
            .pending
            .get(&chat)
            .is_some_and(|pending| pending.serial == serial)
        {
            // Its timeout has already been reported.
            self.older.late.retain(|late| late.serial != serial);
            return;
        }
        let Some(request) = self.older.pending.remove(&chat) else {
            return;
        };
        if request.background {
            self.prefetch.fail_history(&chat, Instant::now());
            self.emit(Event::OlderFetched {
                chat,
                more: true,
                silent: true,
            });
            return;
        }
        self.emit(Event::OlderFetched {
            chat: chat.clone(),
            more: true,
            silent: false,
        });
        // Automatic requests retry quietly, as their timeouts do.
        if request.explicit && self.older.warned.insert(chat) {
            self.emit(Event::Error(error));
        }
    }
}
