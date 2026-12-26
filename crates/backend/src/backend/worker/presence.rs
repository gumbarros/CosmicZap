//! Online presence, ours and that of contacts.

use super::*;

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
