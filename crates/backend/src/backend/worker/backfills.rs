//! One-time updates of rows archived by earlier versions.

use super::*;

impl Worker {
    /// Reclassify previously unsupported Lottie and audio stickers without
    /// replaying the entire message archive. Raw protobufs retain the media
    /// keys.
    pub(super) fn backfill_wrapped_stickers(&mut self) {
        const KEY: &str = "wrapped_stickers";
        if self.archive.meta(KEY).ok().flatten().as_deref() == Some("1") {
            return;
        }
        let rows = match self.archive.unsupported_with_raw() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read archived wrapped stickers: {error}");
                return;
            }
        };
        let mut updated = 0;
        let mut failed = false;
        for (chat, id, raw) in rows {
            let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                continue;
            };
            let base = message.base_message();
            if !base.lottie_sticker_message.is_set() && !base.audio_sticker_message.is_set() {
                continue;
            }
            let Some(content @ Content::Sticker { .. }) = classify(&message) else {
                continue;
            };
            let Some(old) = self.archive.message(&chat, &id).ok().flatten() else {
                continue;
            };
            if old.edited {
                continue;
            }
            match self.archive.set_content(&chat, &id, &content, false) {
                Ok(true) => updated += 1,
                Ok(false) => {}
                Err(error) => {
                    log::warn!("could not reclassify archived wrapped sticker: {error}");
                    failed = true;
                }
            }
        }
        if !failed && let Err(error) = self.archive.set_meta(KEY, "1") {
            log::warn!("could not mark wrapped sticker migration complete: {error}");
        }
        if updated > 0 {
            log::info!("reclassified {updated} archived wrapped stickers");
            self.emit_chats();
        }
    }

    pub(super) fn backfill(&mut self) {
        const VERSION: &str = "4";
        if self.archive.meta("derived").ok().flatten().as_deref() == Some(VERSION) {
            return;
        }
        let rows = match self.archive.rows_with_raw() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read the archive for re-deriving: {error}");
                return;
            }
        };
        let started = Instant::now();
        let mut updated = 0;
        for (chat, id, raw) in rows {
            let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                continue;
            };
            let base = message.base_message();
            let Some(mut content) = classify(&message) else {
                continue;
            };
            let Ok(Some(existing)) = self.archive.message(&chat, &id) else {
                continue;
            };
            if matches!(existing.content, Content::Revoked) {
                continue;
            }
            // Live edits do not replace the original raw protobuf. Its body and
            // mention context are stale, regardless of the content kind.
            if existing.edited {
                continue;
            }
            content.keep_local_paths(&existing.content);
            let mentions = self.mentions_of(&recorded_mention_ids(base));
            let thumbnail = thumbnail_of(base);
            if self
                .archive
                .set_derived(
                    &chat,
                    &id,
                    &content,
                    &mentions,
                    thumbnail.as_deref(),
                    forwarded_of(base),
                )
                .is_ok()
            {
                updated += 1;
            }
        }
        let _ = self.archive.set_meta("derived", VERSION);
        if updated > 0 {
            log::info!(
                "re-derived {updated} archived messages in {:.1?}",
                started.elapsed()
            );
            self.emit_chats();
        }
    }

    /// Moves the messages earlier versions filed under a contact's broadcast
    /// list into the chat with that contact, where they now arrive. The phone
    /// already shows them there, so this is local: nothing is sent.
    ///
    /// It runs at every start: an older build run in between may have filed
    /// more, and a list that has moved has nothing left to find.
    pub(super) fn adopt_broadcast_lists(&mut self) {
        let lists = match self.archive.received_broadcast_lists() {
            Ok(lists) => lists,
            Err(error) => {
                log::warn!("could not read broadcast-list chats: {error}");
                return;
            }
        };
        let (mut chats, mut moved, mut left, mut strangers) = (0, 0, 0, 0);
        for (list, senders) in lists {
            // Only a person's messages have a chat with them to go to; the
            // others stay in the list chat.
            let mut moves = Vec::new();
            for sender in senders {
                let chat = self.canonical_str(&sender);
                let person = Self::jid_of(&chat).is_some_and(|jid| jid.is_pn() || jid.is_lid());
                if person && !self.is_me(&chat) {
                    let name = self.chat_name(&chat, None);
                    moves.push((sender, chat, name));
                } else {
                    strangers += 1;
                }
            }
            match self.archive.adopt_broadcast_list(&list, &moves) {
                Ok(adopted) => {
                    chats += usize::from(adopted.moved > 0);
                    moved += adopted.moved;
                    left += adopted.left;
                }
                Err(error) => log::warn!("could not move a broadcast-list chat: {error}"),
            }
        }
        if moved > 0 {
            log::info!(
                "moved {moved} messages from {chats} broadcast-list chats into their senders' chats; \
                 {left} stayed ({strangers} senders without a chat, or removed or being deleted)"
            );
            self.emit_chats();
        } else if left > 0 {
            log::debug!("{left} messages stay in broadcast-list chats");
        }
    }

    /// Turns archived view-once media, filed as attachments that could never
    /// download, into the view-once placeholder. Only rows without a local
    /// file change, and only their content: an edit flag stays as it was.
    pub(super) fn backfill_view_once(&mut self) {
        const KEY: &str = "view_once_media";
        if self.archive.meta(KEY).ok().flatten().as_deref() == Some("1") {
            return;
        }
        let rows = match self.archive.media_with_raw() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read archived media: {error}");
                return;
            }
        };
        let mut updated = 0;
        for (chat, id, raw) in rows {
            let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                continue;
            };
            let Some(content @ Content::PhoneOnly { .. }) = classify(&message) else {
                continue;
            };
            let Ok(Some(existing)) = self.archive.message(&chat, &id) else {
                continue;
            };
            if existing
                .content
                .media()
                .is_none_or(|media| media.path.is_some())
            {
                continue;
            }
            if self
                .archive
                .set_content(&chat, &id, &content, existing.edited)
                .is_ok()
            {
                updated += 1;
            }
        }
        let _ = self.archive.set_meta(KEY, "1");
        if updated > 0 {
            log::info!("marked {updated} archived messages as view once");
            self.emit_chats();
        }
    }

    /// Adds album parent ids to archived pictures and videos without
    /// re-deriving edited text or any other locally preserved state.
    pub(super) fn backfill_media_albums(&mut self) {
        const KEY: &str = "media_albums";
        if self.archive.meta(KEY).ok().flatten().as_deref() == Some("1") {
            return;
        }
        let rows = match self.archive.rows_with_raw() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read archived media albums: {error}");
                return;
            }
        };
        let mut updated = 0;
        let mut failed = false;
        for (chat, id, raw) in rows {
            let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                continue;
            };
            let album = album_media(message.base_message(), media(None, None, None, None)).album;
            let Some(album) = album else { continue };
            let existing = match self.archive.message(&chat, &id) {
                Ok(Some(existing)) => existing,
                Ok(None) => continue,
                Err(_) => {
                    failed = true;
                    continue;
                }
            };
            let mut content = existing.content;
            let media = match &mut content {
                Content::Image { media, .. }
                | Content::Video {
                    media, note: false, ..
                } => media,
                _ => continue,
            };
            if media.album.as_deref() == Some(&album) {
                continue;
            }
            media.album = Some(album);
            if self
                .archive
                .set_derived(
                    &chat,
                    &id,
                    &content,
                    &existing.mentions,
                    existing.thumbnail.as_deref(),
                    existing.forwarded,
                )
                .is_ok()
            {
                updated += 1;
            } else {
                failed = true;
            }
        }
        if !failed {
            let _ = self.archive.set_meta(KEY, "1");
        } else {
            log::warn!("could not update some archived media-album items; will retry on startup");
        }
        if updated > 0 {
            log::info!("grouped {updated} archived media-album items");
            self.emit_chats();
        }
    }

    /// Marks archived round video messages, filed before videos told them
    /// apart, so they draw as circles. Only that flag changes: deriving the
    /// whole row again would drop edits and local paths.
    pub(super) fn backfill_video_notes(&mut self) {
        const KEY: &str = "video_notes";
        if self.archive.meta(KEY).ok().flatten().as_deref() == Some("1") {
            return;
        }
        let rows = match self.archive.videos_with_raw() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read archived videos: {error}");
                return;
            }
        };
        let mut updated = 0;
        for (chat, id, raw) in rows {
            let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                continue;
            };
            let base = message.base_message();
            if base.video_message.as_option().is_some() || base.ptv_message.as_option().is_none() {
                continue;
            }
            let Ok(Some(existing)) = self.archive.message(&chat, &id) else {
                continue;
            };
            let mut content = existing.content;
            let Content::Video { note, .. } = &mut content else {
                continue;
            };
            if *note {
                continue;
            }
            *note = true;
            if self
                .archive
                .set_content(&chat, &id, &content, existing.edited)
                .is_ok()
            {
                updated += 1;
            }
        }
        let _ = self.archive.set_meta(KEY, "1");
        if updated > 0 {
            log::info!("marked {updated} archived video messages as round");
            self.emit_chats();
        }
    }

    /// Moves the clips of motion photos, filed as unsupported messages before
    /// they were recognised, to their photos.
    pub(super) fn backfill_motion_photos(&mut self) {
        const KEY: &str = "motion_photo_children";
        if self.archive.meta(KEY).ok().flatten().as_deref() == Some("1") {
            return;
        }
        let rows = match self.archive.unsupported_with_raw() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read archived unsupported messages: {error}");
                return;
            }
        };
        let mut removed = 0;
        let mut failed = false;
        for (chat, id, raw) in rows {
            let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                continue;
            };
            let base = message.base_message();
            if !motion_photo_child(base) {
                continue;
            }
            if let Some((parent, clip)) = motion_clip(base) {
                let filed = self.archive.message(&chat, &id).and_then(|row| match row {
                    Some(row) => self
                        .archive
                        .put_motion_clip(&chat, &parent, &row.sender, &clip)
                        .map(drop),
                    None => Ok(()),
                });
                if let Err(error) = filed {
                    log::warn!("could not move an archived motion clip: {error}");
                    failed = true;
                    continue;
                }
            }
            match self.archive.delete_message(&chat, &id) {
                Ok(_) => removed += 1,
                Err(error) => {
                    log::warn!("could not remove an archived motion clip: {error}");
                    failed = true;
                }
            }
        }
        if !failed {
            let _ = self.archive.set_meta(KEY, "1");
        }
        if removed > 0 {
            log::info!("removed {removed} archived motion photo clips");
            self.emit_chats();
        }
    }

    /// Removes the HD copies of photos and videos, filed as unsupported
    /// messages before they were recognised. Their standard copies stay.
    pub(super) fn backfill_hd_copies(&mut self) {
        self.remove_archived_unsupported("hd_copies", hd_copy, "HD copies");
    }

    /// Removes the notices that someone mentioned a group in their status,
    /// filed as unsupported messages before they were recognised (#595).
    pub(super) fn backfill_group_status_mentions(&mut self) {
        self.remove_archived_unsupported(
            "group_status_mentions",
            group_status_mention,
            "group status mentions",
        );
    }

    /// Removes, once (`key` records it), the archived unsupported messages
    /// `hidden` recognises as nothing to show.
    pub(super) fn remove_archived_unsupported(
        &mut self,
        key: &str,
        hidden: fn(&wa::Message) -> bool,
        what: &str,
    ) {
        if self.archive.meta(key).ok().flatten().as_deref() == Some("1") {
            return;
        }
        let rows = match self.archive.unsupported_with_raw() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("could not read archived unsupported messages: {error}");
                return;
            }
        };
        let mut removed = 0;
        let mut failed = false;
        for (chat, id, raw) in rows {
            let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                continue;
            };
            if !hidden(message.base_message()) {
                continue;
            }
            match self.archive.delete_message(&chat, &id) {
                Ok(_) => removed += 1,
                Err(error) => {
                    log::warn!("could not remove an archived message ({what}): {error}");
                    failed = true;
                }
            }
        }
        if !failed {
            let _ = self.archive.set_meta(key, "1");
        }
        if removed > 0 {
            log::info!("removed {removed} archived {what}");
            self.emit_chats();
        }
    }
}
