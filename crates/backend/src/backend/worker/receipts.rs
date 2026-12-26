//! Delivery, read, and played receipts, in and out.

use super::*;

/// Whether a read or played receipt addressed to `to` goes out. `wanted` is the
/// reader's own setting for this kind of receipt.
///
/// The library's persisted privacy value is refreshed during connection setup,
/// which can finish after messages arrive and does not track later phone edits.
/// Check the account before disclosing a read/play; an unavailable setting is
/// not permission to send a receipt. Chat-state sync does not use this gate.
pub(super) async fn receipt_allowed(
    client: &Client,
    to: &Jid,
    commands: &mpsc::UnboundedSender<Command>,
    wanted: bool,
) -> bool {
    if to.is_group() {
        return wanted;
    }
    match client.fetch_privacy_settings().await {
        Ok(settings) => {
            let allowed = account_allows_receipts(&settings);
            let _ = commands.send(Command::ReceiptsPrivacy { disabled: !allowed });
            let hides = client
                .persistence_manager()
                .get_device_snapshot()
                .read_receipts_disabled;
            receipt_goes(to, wanted, allowed, hides)
        }
        Err(error) => {
            log::debug!("receipt withheld: account privacy unavailable: {error}");
            false
        }
    }
}

/// Whether a receipt outside groups goes out. With receipts on it goes to the
/// sender. With them off in the account, WhatsApp still tells our own devices,
/// as `read-self` or `played-self`, so the phone stops counting the message as
/// unread (#834) or unheard (#501). whatsapp-rust sends that form when it knows
/// they are off (`library_hides`), and only to a person: a status or a
/// broadcast list would get the visible one. Until it knows, nothing goes, so
/// the sender never learns of a read or play the account hides.
pub(super) fn receipt_goes(
    to: &Jid,
    wanted: bool,
    account_allows: bool,
    library_hides: bool,
) -> bool {
    if account_allows {
        return wanted;
    }
    library_hides && !to.is_status_broadcast() && !to.is_broadcast_list()
}

/// Read receipts grouped by where they go, each with the message ids it
/// names. A group's carry each message's sender. A message received through
/// a broadcast list goes back to that list with its sender, which is how
/// WhatsApp addresses a list message's receipt; the others go to the chat.
pub(super) fn read_receipt_batches(
    is_group: bool,
    ids: Vec<(String, String, Option<String>)>,
) -> BTreeMap<(Option<String>, Option<String>), Vec<String>> {
    let mut batches: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for (id, sender, list) in ids {
        let sender = (is_group || list.is_some()).then_some(sender);
        batches.entry((list, sender)).or_default().push(id);
    }
    batches
}
