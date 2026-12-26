//! Account privacy settings and the wait before private content is shown.

use super::*;

/// Whether private content may be shown yet, and the recovery of the phone's lock state.
pub(super) struct PrivacyGate {
    /// Private content may reach the UI.
    pub(super) ready: bool,
    /// Phone lock state is known to be mirrored in the archive.
    pub(super) confirmed: bool,
    /// Lock state must be rebuilt from a snapshot rather than caught up.
    pub(super) snapshot: bool,
    /// When content is shown even though lock state is still unconfirmed.
    pub(super) reveal_at: Option<Instant>,
    pub(super) attempts: u32,
    pub(super) warned: bool,
    pub(super) recovering: bool,
    pub(super) generation: u64,
    pub(super) retry: Instant,
}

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

impl Worker {
    pub(super) fn refresh_legacy_preferences(&mut self) {
        if self.privacy.confirmed
            || self.privacy.recovering
            || Instant::now() < self.privacy.retry
            || !matches!(self.status, LinkStatus::Connected)
        {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        if !self.privacy.ready && self.privacy.reveal_at.is_none() {
            self.privacy.reveal_at = Some(Instant::now() + PRIVACY_GRACE);
        }
        self.privacy.recovering = true;
        let sender = self.wa_sender.clone();
        let generation = self.privacy.generation;
        // Chat locks live in RegularLow. A snapshot discards and rebuilds the
        // collection, which only an archive that predates lock mirroring needs;
        // an incremental sync waits for the library's own first sync instead of
        // racing it.
        let mode = if self.privacy.snapshot {
            whatsapp_rust::AppStateResyncMode::Snapshot
        } else {
            whatsapp_rust::AppStateResyncMode::Incremental
        };
        if !self.privacy.ready {
            self.emit(Event::Syncing(true));
        }
        // An upgraded archive also recovers mute settings and pin order from
        // RegularHigh once, but only the lock collection holds content back.
        let mut collections = vec![whatsapp_rust::WAPatchName::RegularLow];
        if self.privacy.snapshot {
            collections.push(whatsapp_rust::WAPatchName::RegularHigh);
        }
        tokio::spawn(async move {
            use whatsapp_rust::WAPatchName;
            let (locks, complete) = match client.resync_app_state(collections, mode).await {
                Ok(report) => {
                    if !report.all_synced() {
                        log::warn!(
                            "chat settings recovery incomplete ({mode:?}): fatal {:?}, retryable {:?}, skipped {:?}",
                            report.fatal,
                            report.retryable,
                            report.skipped
                        );
                    }
                    (
                        report.synced.contains(&WAPatchName::RegularLow),
                        report.all_synced(),
                    )
                }
                Err(error) => {
                    log::warn!("chat settings recovery failed ({mode:?}): {error}");
                    (false, false)
                }
            };
            // Use the same queue as the replayed mutations, so lock updates
            // are applied before the completion marker can expose chat rows.
            let _ = sender.send(RuntimeEvent::PreferencesRecovered {
                generation,
                locks,
                complete,
            });
        });
    }

    /// `locks` says the lock collection synced; `complete` that everything
    /// requested did, so the one-time recovery need not run again.
    pub(super) fn preferences_recovered(&mut self, generation: u64, locks: bool, complete: bool) {
        // A completed task from an unlinked device cannot authorize showing
        // chats belonging to the next linked account.
        if generation != self.privacy.generation {
            return;
        }
        self.privacy.recovering = false;
        if locks
            && (!complete
                || self
                    .archive
                    .set_meta("chat_privacy_ready_v1", "complete")
                    .is_ok())
        {
            // Without `complete` the marker stays unset, so the next start
            // retries the settings this run could not recover.
            self.privacy.confirmed = true;
            self.privacy.snapshot = false;
            self.privacy.reveal_at = None;
            self.reveal_private_content();
        } else {
            self.privacy.attempts = self.privacy.attempts.saturating_add(1);
            self.privacy.retry = Instant::now() + privacy_backoff(self.privacy.attempts);
            log::warn!(
                "chat lock state recovery failed (attempt {}); retrying later",
                self.privacy.attempts
            );
            // Waiting longer does not help a failed sync: show what is known.
            self.reveal_unconfirmed();
        }
    }

    pub(super) fn reveal_unconfirmed_after_grace(&mut self) {
        if self
            .privacy
            .reveal_at
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.reveal_unconfirmed();
        }
    }

    /// Shows chats whose lock state could not be confirmed yet. Chats already
    /// known to be locked stay hidden, and later lock updates still apply.
    pub(super) fn reveal_unconfirmed(&mut self) {
        self.privacy.reveal_at = None;
        if self.privacy.ready {
            return;
        }
        self.reveal_private_content();
        if !self.privacy.warned {
            self.privacy.warned = true;
            self.emit(Event::Info(crate::i18n::gettext(self.locale, "Couldn't confirm which chats are locked on your phone yet. Chats locked there may appear until they sync.").into_owned()));
        }
    }

    pub(super) fn reveal_private_content(&mut self) {
        if self.privacy.ready {
            return;
        }
        self.privacy.ready = true;
        self.load_state();
        self.publish_blocklist(None);
        self.emit(Event::Syncing(self.syncing));
        // A call that was withheld while the locks were unknown is re-sent now that they are: the
        // chat it belongs to can finally be judged private or not, so it rings against the right
        // lock state instead of being dropped for the whole recovery.
        self.replay_call();
        self.emit_call_log();
        // The picker may have been sent an empty Received shelf meanwhile.
        self.emit_stickers();
        self.emit_starred();
        // The Updates page was withheld with the other private content.
        self.emit_statuses();
        // Answer the reads made while content was withheld, now that the
        // chat list they belong to has been sent.
        for page in std::mem::take(&mut self.withheld_pages) {
            match page {
                WithheldPage::Page(chat, before) => self.send_page(&chat, before),
                WithheldPage::Until(chat, id, before) => self.load_until(chat, id, before),
                WithheldPage::Media(chat, request) => self.load_chat_media(chat, request),
            }
        }
    }

    pub(super) fn set_account_privacy(&self, kind: PrivacyKind, choice: PrivacyChoice) {
        let Some((category, value)) = privacy::wire_set(kind, choice) else {
            let _ = self.commands.send(Command::AccountPrivacyFailed { kind });
            return;
        };
        let Some(client) = self.client.clone() else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp").into_owned(),
            ));
            let _ = self.commands.send(Command::AccountPrivacyFailed { kind });
            return;
        };
        let commands = self.commands.clone();
        tokio::spawn(async move {
            match client.set_privacy_setting(category, value).await {
                Ok(_) => {
                    let _ = commands.send(Command::AccountPrivacySaved { kind });
                }
                Err(error) => {
                    log::debug!("privacy setting not written: {error}");
                    let _ = commands.send(Command::AccountPrivacyFailed { kind });
                }
            }
        });
    }
}

impl Worker {
    /// Asks the phone for the account privacy snapshot again.
    pub(super) fn fetch_account_privacy(&self) {
        if let Some(client) = self.client.clone() {
            let commands = self.commands.clone();
            tokio::spawn(async move {
                publish_account_privacy(&client, &commands).await;
            });
        }
    }
}
