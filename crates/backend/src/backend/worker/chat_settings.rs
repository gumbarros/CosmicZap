//! Pins, mutes, and locks chats.

use super::*;

impl Worker {
    /// Pins or unpins a chat, here and on the phone.
    pub(super) fn set_chat_pinned(&mut self, chat: ChatId, pinned: bool) {
        let _ = self.archive.set_pinned(&chat, pinned);
        self.emit_chat(&chat);
        self.tell_phone(&chat, move |client, jid| async move {
            if pinned {
                client.chat_actions().pin_chat(&jid).await
            } else {
                client.chat_actions().unpin_chat(&jid).await
            }
            .map_err(|error| error.to_string())
        });
    }

    /// Mutes or unmutes a chat, here and on the phone.
    pub(super) fn set_chat_muted(&mut self, chat: ChatId, until: Option<i64>) {
        let _ = self.archive.set_muted(&chat, until);
        self.emit_chat(&chat);
        let channel = chat.ends_with("@newsletter");
        self.tell_phone(&chat, move |client, jid| async move {
            // A channel also keeps its own mute on the server, which
            // WhatsApp Web toggles as the channel's Mute.
            if channel
                && let Err(error) = client
                    .newsletter()
                    .set_admin_mute(&jid, until.is_some())
                    .await
            {
                log::debug!("channel mute not sent: {error}");
            }
            match until {
                None => client.chat_actions().unmute_chat(&jid).await,
                Some(0) => client.chat_actions().mute_chat(&jid).await,
                Some(seconds) => {
                    client
                        .chat_actions()
                        .mute_chat_until(&jid, seconds * 1000)
                        .await
                }
            }
            .map_err(|error| error.to_string())
        });
    }

    /// Locks or unlocks a chat, here and on the phone.
    pub(super) fn set_chat_locked(&mut self, chat: ChatId, locked: bool) {
        let _ = self.archive.set_locked(&chat, locked);
        self.emit_chat(&chat);
        self.tell_phone(&chat, move |client, jid| async move {
            if locked {
                client.chat_actions().lock_chat(&jid).await
            } else {
                client.chat_actions().unlock_chat(&jid).await
            }
            .map_err(|error| error.to_string())
        });
    }
}
