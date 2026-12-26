//! Online presence, ours and that of contacts.

use super::*;

/// Our online presence, and whose presence was asked for.
pub(super) struct PresenceState {
    /// Whether the window is focused and visible.
    pub(super) wanted: bool,
    /// When `wanted` last changed.
    pub(super) changed: Instant,
    /// The presence last confirmed on this connection.
    pub(super) sent: Option<bool>,
    /// A presence request currently awaiting its result.
    pub(super) in_flight: bool,
    /// Push-name sync can trigger a library-owned availability announcement.
    pub(super) refresh_pending: bool,
    /// Invalidates completions from an older connection.
    pub(super) generation: u64,
    /// Direct chats whose contact's presence was asked for.
    pub(super) subscribed: HashSet<String>,
    /// Direct chats whose contact's presence is asked for once connected.
    pub(super) waiting: HashSet<String>,
}

impl Worker {
    /// Tells the chat that we started or stopped typing.
    pub(super) fn send_composing(&mut self, chat: ChatId, composing: bool) {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(&chat)) else {
            return;
        };
        tokio::spawn(async move {
            let result = if composing {
                client.chatstate().send_composing(&jid).await
            } else {
                client.chatstate().send_paused(&jid).await
            };
            if let Err(error) = result {
                log::debug!("chat state not sent: {error}");
            }
        });
    }
}

/// The id a contact's presence is asked for under: the privacy id when the
/// library knows it. The privacy token sent along is filed under that id, and
/// WhatsApp has been seen to leave a request addressed to the number unanswered.
pub(super) async fn presence_target(client: &Client, jid: Jid) -> Jid {
    if jid.is_lid() {
        return jid;
    }
    match client.get_lid_pn_entry(&jid).await {
        Ok(Some(entry)) => format!("{}@lid", entry.lid).parse().unwrap_or(jid),
        _ => jid,
    }
}

/// How long CosmicZap stays "available" after the window loses focus.
pub(super) const PRESENCE_LINGER: Duration = Duration::from_secs(10);

impl Worker {
    pub(super) fn set_online(&mut self, online: bool) {
        if self.presence.wanted != online {
            self.presence.wanted = online;
            self.presence.changed = Instant::now();
        }
        // Coming back is announced at once; leaving waits for the tick, so a
        // quick switch to another window does not flap.
        if online || self.unavailable_due() {
            self.announce_presence(online);
        }
    }

    /// Announces the current state, once the offline linger has elapsed.
    pub(super) fn settle_presence(&mut self) {
        if self.presence.wanted || self.unavailable_due() {
            self.announce_presence(self.presence.wanted);
        }
    }

    pub(super) fn unavailable_due(&self) -> bool {
        !self.presence.wanted
            && self.presence.sent != Some(false)
            && self.presence.changed.elapsed() >= PRESENCE_LINGER
    }

    /// WhatsApp holds back push notifications on the phone while a linked
    /// device is available, as WhatsApp Web does while its tab has focus.
    pub(super) fn announce_presence(&mut self, online: bool) {
        if self.presence.sent == Some(online)
            || self.presence.in_flight
            || !matches!(self.status, LinkStatus::Connected)
        {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.presence.in_flight = true;
        let generation = self.presence.generation;
        let sender = self.wa_sender.clone();
        tokio::spawn(async move {
            let presence = client.presence();
            let result = if online {
                presence.set_available().await
            } else {
                presence.set_unavailable().await
            };
            if let Err(error) = &result {
                log::debug!("presence not announced: {error}");
            }
            let _ = sender.send(RuntimeEvent::PresenceSent {
                generation,
                online,
                succeeded: result.is_ok(),
            });
        });
    }

    pub(super) fn presence_sent(&mut self, generation: u64, online: bool, succeeded: bool) {
        if generation != self.presence.generation {
            return;
        }
        self.presence.in_flight = false;
        if self.presence.refresh_pending {
            self.presence.refresh_pending = false;
            self.presence.sent = None;
            self.announce_presence(self.presence.wanted);
        } else if succeeded {
            self.presence.sent = Some(online);
            self.settle_presence();
        }
    }

    pub(super) fn push_name_synced(&mut self) {
        self.presence.sent = None;
        if self.presence.in_flight {
            self.presence.refresh_pending = true;
        } else {
            self.announce_presence(self.presence.wanted);
        }
    }

    /// Asks for a contact's online state and last seen, once per contact. A
    /// request made before the connection, as for the chat reopened at
    /// startup, or one that fails waits for the next connection. The library
    /// renews the ones that were sent.
    pub(super) fn subscribe_presence(&mut self, chat: ChatId) {
        let Some(jid) = Self::jid_of(&chat) else {
            return;
        };
        let Some(client) = self
            .client
            .clone()
            .filter(|_| matches!(self.status, LinkStatus::Connected))
        else {
            self.presence.waiting.insert(chat);
            return;
        };
        if !self.presence.subscribed.insert(chat.clone()) {
            return;
        }
        let sender = self.wa_sender.clone();
        tokio::spawn(async move {
            let target = presence_target(&client, jid).await;
            if let Err(error) = client.presence().subscribe(target).await {
                log::debug!("presence not subscribed: {error}");
                let _ = sender.send(RuntimeEvent::PresenceNotSubscribed { chat });
            }
        });
    }
}
