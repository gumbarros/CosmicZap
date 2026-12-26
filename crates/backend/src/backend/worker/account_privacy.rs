//! Account privacy settings and the wait before private content is shown.

use super::*;

pub(super) fn account_allows_receipts(
    settings: &whatsapp_rust::wacore::iq::privacy::PrivacySettingsResponse,
) -> bool {
    use whatsapp_rust::wacore::iq::privacy::{PrivacyCategory, PrivacyValue};
    matches!(
        settings.get_value(&PrivacyCategory::ReadReceipts),
        Some(PrivacyValue::All)
    )
}

/// Fetches the account privacy snapshot and hands it to the interface. A
/// failed fetch is reported as such: the rows stay disabled rather than
/// showing an invented value.
pub(super) async fn publish_account_privacy(
    client: &Client,
    commands: &mpsc::UnboundedSender<Command>,
) {
    match client.fetch_privacy_settings().await {
        Ok(settings) => {
            let disabled = !account_allows_receipts(&settings);
            let values = privacy::values_from_response(&settings);
            let _ = commands.send(Command::AccountPrivacy {
                values,
                failed: false,
            });
            let _ = commands.send(Command::ReceiptsPrivacy { disabled });
        }
        Err(error) => {
            log::debug!("privacy settings not fetched: {error}");
            let _ = commands.send(Command::AccountPrivacy {
                values: Vec::new(),
                failed: true,
            });
        }
    }
}

/// The devices picked in Settings last among commands queued before the worker existed.
pub(super) fn newest_device_preferences(
    queued: &VecDeque<Command>,
) -> Option<crate::settings::DevicePreferences> {
    queued.iter().rev().find_map(|command| match command {
        Command::SetPreferredDevices(devices) => Some(devices.clone()),
        _ => None,
    })
}

/// How long private content waits for phone lock state before it is shown
/// unconfirmed. A healthy sync answers well within this.
pub(super) const PRIVACY_GRACE: Duration = Duration::from_secs(10);

/// Waits longer after each failed lock-state recovery, so a collection the
/// server keeps refusing is not rebuilt every few seconds.
pub(super) fn privacy_backoff(attempts: u32) -> Duration {
    Duration::from_secs(30)
        .saturating_mul(1 << attempts.saturating_sub(1).min(5))
        .min(Duration::from_secs(15 * 60))
}
