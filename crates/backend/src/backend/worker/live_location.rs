//! Live location shares and their updates.

use super::*;

/// Builds the live location content for a message, plus the id of the
/// message it quotes, which may be the start of the share it continues.
pub(super) fn live_location_of(base: &wa::Message) -> Option<(Content, Option<String>)> {
    if let Some(live) = base.live_location_message.as_option() {
        let reference = live
            .context_info
            .as_option()
            .and_then(|context| context.stanza_id.clone())
            .filter(|id| !id.is_empty());
        return Some((live_location_content(live, false), reference));
    }
    if let Some(location) = base.location_message.as_option()
        && location.is_live == Some(true)
    {
        return Some((
            Content::LiveLocation {
                latitude: location.degrees_latitude.unwrap_or(0.0),
                longitude: location.degrees_longitude.unwrap_or(0.0),
                accuracy_m: location.accuracy_in_meters,
                speed_mps: location.speed_in_mps,
                heading_deg: location.degrees_clockwise_from_magnetic_north,
                sequence: 0,
                ended: false,
                updated: 0,
                newer_on_phone: false,
            },
            None,
        ));
    }
    None
}

pub(super) fn live_location_content(
    live: &wa::message::LiveLocationMessage,
    ended: bool,
) -> Content {
    Content::LiveLocation {
        latitude: live.degrees_latitude.unwrap_or(0.0),
        longitude: live.degrees_longitude.unwrap_or(0.0),
        accuracy_m: live.accuracy_in_meters,
        speed_mps: live.speed_in_mps,
        heading_deg: live.degrees_clockwise_from_magnetic_north,
        sequence: live.sequence_number.unwrap_or(0),
        ended,
        updated: 0,
        newer_on_phone: false,
    }
}

/// Carries a stored live location's notice about the positions the phone
/// keeps to itself into a replayed classification of the same message. A
/// replay brings no newer readable position, so the notice stands; only an
/// advancing position or a share the phone reports as finished takes it back.
pub(super) fn keep_live_location_notice(incoming: &mut Content, existing: &Message) {
    if !matches!(incoming, Content::LiveLocation { .. }) {
        return;
    }
    let stored = matches!(
        existing.content,
        Content::LiveLocation {
            newer_on_phone: true,
            ..
        }
    );
    // `live_location_newer` needs the share, so decide before borrowing the
    // incoming content's own fields.
    let advances = live_location_newer(existing, incoming);
    let ended = matches!(incoming, Content::LiveLocation { ended: true, .. });
    let Content::LiveLocation { newer_on_phone, .. } = incoming else {
        return;
    };
    *newer_on_phone = stored && !advances && !ended;
}

/// The last position of a share that history reports as finished.
pub(super) fn finished_live_location(
    last: &wa::message::LiveLocationMessage,
    sent: i64,
) -> Content {
    let mut content = live_location_content(last, true);
    if let Content::LiveLocation { updated, .. } = &mut content {
        *updated = sent + i64::from(last.time_offset.unwrap_or(0));
    }
    content
}

/// How long a sender's live location may go without a position before a
/// position that names no message starts a new share instead of moving it.
pub(super) const LIVE_LOCATION_GAP: i64 = 15 * 60;

/// Unix seconds of a stored live location's latest position.
pub(super) fn live_location_time(message: &Message) -> i64 {
    match message.content {
        Content::LiveLocation { updated, .. } if updated > 0 => updated,
        _ => message.timestamp,
    }
}

/// Whether `incoming` moves the stored live location `share` forward. An
/// ended share takes no more positions. Sequence numbers order positions
/// when both carry one, and arrival time orders the rest.
pub(super) fn live_location_newer(share: &Message, incoming: &Content) -> bool {
    let (
        Content::LiveLocation {
            sequence: old,
            ended,
            ..
        },
        Content::LiveLocation {
            sequence: new,
            updated,
            ..
        },
    ) = (&share.content, incoming)
    else {
        return false;
    };
    if *ended {
        false
    } else if *old > 0 && *new > 0 {
        new > old
    } else {
        *updated > live_location_time(share)
    }
}

impl Worker {
    /// Applies a live location position to the share it belongs to, so a
    /// moving sender keeps one bubble and one archive row. Returns false when
    /// the message starts a share, which is then stored like any other.
    pub(super) fn update_live_location(
        &mut self,
        chat: &str,
        sender: &str,
        base: &wa::Message,
        info: &MessageInfo,
    ) -> bool {
        let Some((mut content, reference)) = live_location_of(base) else {
            return false;
        };
        let now = info.timestamp.as_secs();
        if let Content::LiveLocation { updated, .. } = &mut content {
            *updated = now;
        }
        let Some((mut share, named)) = self.live_share(chat, sender, &info.id, reference, now)
        else {
            return false;
        };
        if !live_location_newer(&share, &content) {
            // A position the named share already has, or an older one,
            // changes nothing. One that only looks like it continues the
            // sender's latest share starts a new share instead.
            return named;
        }
        share.content = content;
        if let Some(thumbnail) = thumbnail_of(base) {
            share.thumbnail = Some(thumbnail);
        }
        // The row keeps its start time, so a moving share does not reorder
        // the chat list or the conversation.
        if let Err(error) = self.archive.insert_message(&share, None) {
            log::warn!("could not store a live location update: {error}");
            return true;
        }
        self.emit_message(chat, &share.id);
        true
    }

    /// Whether a masked live location only continues the share `sender`
    /// last posted in this chat. Linked devices cannot follow the position,
    /// so a share keeps the one bubble it started with: the card it already
    /// shows keeps its last position and says the newer ones are on the
    /// phone, and a share this device was never able to read keeps its
    /// single placeholder.
    pub(super) fn absorb_masked_live_location(
        &mut self,
        chat: &str,
        sender: &str,
        id: &str,
        info: &MessageInfo,
    ) -> bool {
        let now = info.timestamp.as_secs();
        if self.mark_share_on_the_phone(chat, sender, now) {
            return true;
        }
        let Ok(Some(latest)) = self.archive.latest_id_from(chat, sender) else {
            return false;
        };
        if latest == id {
            return false;
        }
        self.archive
            .message(chat, &latest)
            .ok()
            .flatten()
            .is_some_and(|message| {
                matches!(
                    message.content,
                    Content::PhoneOnly {
                        live_location: true,
                        ..
                    }
                ) && info.timestamp.as_secs() - message.timestamp <= LIVE_LOCATION_LIMIT
            })
    }

    /// Whether the sender's share in this chat is a card, marking it as the
    /// one that cannot follow the phone's newer positions, and whether the
    /// position that arrived belongs to it. That card is the share's whole
    /// row, so it owns the fact instead of the chat growing a second bubble.
    pub(super) fn mark_share_on_the_phone(&mut self, chat: &str, sender: &str, now: i64) -> bool {
        let since = now - LIVE_LOCATION_LIMIT;
        let Ok(Some(latest)) = self.archive.unique_live_location(chat, sender, since) else {
            return false;
        };
        let Ok(Some(mut share)) = self.archive.message(chat, &latest) else {
            return false;
        };
        // The share's newest position may be newer than this event: a masked
        // event that arrives out of order says nothing about positions the
        // card already shows, so it must not claim the phone holds them.
        if live_location_time(&share) > now {
            return false;
        }
        if share.content.live_location_over(share.timestamp, now) {
            return false;
        }
        let Content::LiveLocation { newer_on_phone, .. } = &mut share.content else {
            return false;
        };
        if *newer_on_phone {
            return true;
        }
        *newer_on_phone = true;
        if let Err(error) = self.archive.insert_message(&share, None) {
            log::warn!("could not store a live location position notice: {error}");
        }
        self.emit_message(chat, &latest);
        true
    }

    /// The stored live location that a position from `sender` updates: the
    /// message it names, the same message again, or the sender's share in
    /// this chat that last moved within [`LIVE_LOCATION_GAP`]. The flag tells
    /// whether the position named its share.
    pub(super) fn live_share(
        &self,
        chat: &str,
        sender: &str,
        id: &str,
        reference: Option<String>,
        now: i64,
    ) -> Option<(Message, bool)> {
        let ours = |message: &Message| {
            message.sender == sender && matches!(message.content, Content::LiveLocation { .. })
        };
        for candidate in reference.iter().map(String::as_str).chain([id]) {
            if let Ok(Some(message)) = self.archive.message(chat, candidate)
                && ours(&message)
            {
                return Some((message, true));
            }
        }
        let latest = self
            .archive
            .latest_live_location(chat, sender, now - LIVE_LOCATION_LIMIT)
            .ok()??;
        let message = self.archive.message(chat, &latest).ok()??;
        let moving = !message.content.live_location_over(message.timestamp, now)
            && now - live_location_time(&message) <= LIVE_LOCATION_GAP;
        moving.then_some((message, false))
    }
}
