//! Deletes and revokes messages, and removes or empties chats.

use super::*;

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
