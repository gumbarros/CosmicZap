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
