//! Starts, watches, and ends the linked session.

use super::*;

/// What a device being linked shows: the QR code, or the number and its code.
#[derive(Default)]
pub(super) struct Pairing {
    pub(super) phone: Option<String>,
    pub(super) code: Option<String>,
    pub(super) qr: Option<String>,
}

impl Worker {
    /// Applies the proxy setting.
    pub(super) async fn set_proxy(&mut self, setting: String) {
        crate::proxy::configure(&setting);
        // Reconnect so the WhatsApp connection uses the new route.
        if self.handle.is_some() {
            self.stop_bot().await;
            self.start_bot().await;
        }
    }
}

impl Worker {
    /// Reconnects a connected link after the machine woke up, as the system
    /// reports it (fastframe-power's `Resumed`). See
    /// `link_watch`.
    pub(super) fn resumed(&mut self) {
        let Some(client) = self
            .client
            .clone()
            .filter(|_| matches!(self.status, LinkStatus::Connected))
        else {
            return;
        };
        log::info!("link: the machine woke up, reconnecting");
        self.set_status(LinkStatus::Connecting);
        tokio::spawn(async move { client.reconnect_immediately().await });
    }

    /// Reconnects a link that has received nothing for longer than a working
    /// one can, or whose socket was lost without a matching disconnect event.
    /// See `link_watch`.
    pub(super) fn watch_link(&mut self) {
        let client = self
            .client
            .clone()
            .filter(|_| matches!(self.status, LinkStatus::Connected));
        let frames = client.as_ref().map(|client| client.stats().frames_received);
        let verdict = self.link_watch.check(
            Instant::now(),
            frames,
            client
                .as_ref()
                .is_some_and(|client| client.is_socket_connected()),
        );
        let Some(client) = client else {
            return;
        };
        match verdict {
            link_watch::Verdict::Healthy => return,
            link_watch::Verdict::Silent(quiet) => {
                log::warn!(
                    "link: nothing received for {} s, reconnecting",
                    quiet.as_secs()
                );
            }
            link_watch::Verdict::SocketLost => {
                log::warn!("link: socket disconnected while reported connected, reconnecting");
            }
        }
        self.set_status(LinkStatus::Connecting);
        tokio::spawn(async move { client.reconnect_immediately().await });
    }

    pub(super) fn set_syncing(&mut self, syncing: bool) {
        if self.syncing != syncing {
            self.syncing = syncing;
            self.emit(Event::Syncing(syncing));
        }
    }

    pub(super) fn unlinked(&self) -> LinkStatus {
        LinkStatus::Unlinked {
            qr: self.pairing.qr.clone(),
            pair_code: self.pairing.code.clone(),
            pairing_phone: self.pairing.phone.clone(),
        }
    }

    pub(super) async fn start_bot(&mut self) {
        let path = self.dirs.session_db();
        if matches!(path.try_exists(), Ok(false))
            && let Err(error) = self.archive.reset_call_log_state()
        {
            log::warn!("[CALL] could not reset the Calls view for a fresh link: {error}");
            self.set_status(LinkStatus::Failed(
                crate::i18n::gettext(self.locale, "Couldn't clear call history.").into_owned(),
            ));
            return;
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let store = match device_store::open(self.locale, &path).await {
            Ok(store) => store,
            Err(error) => {
                self.set_status(LinkStatus::Failed(
                    crate::i18n::gettext(self.locale, "Could not open the device store: {error}")
                        .replace("{error}", &error.to_string()),
                ));
                return;
            }
        };
        match self.build_bot(store).await {
            Ok(bot) => {
                let handle = bot.spawn();
                let client = handle.client();
                // A store with no paired phone is not linked yet: `Connecting`
                // would leave the linking screen for an empty chat list.
                let status = if client.pn().is_some() {
                    LinkStatus::Connecting
                } else {
                    self.unlinked()
                };
                self.client = Some(client);
                self.handle = Some(handle);
                self.set_status(status);
            }
            Err(error) => self.set_status(LinkStatus::Failed(
                crate::i18n::gettext(self.locale, "Could not start WhatsApp: {error}")
                    .replace("{error}", &error.to_string()),
            )),
        }
    }

    /// The protocol client over `store`, not started yet.
    pub(super) async fn build_bot(
        &self,
        store: whatsapp_rust::store::SqliteStore,
    ) -> Result<Bot, whatsapp_rust::bot::BotBuilderError> {
        let sender = self.wa_sender.clone();
        let mut cache_config = whatsapp_rust::CacheConfig::default();
        cache_config.original_message_resolver = Some(Arc::new(message_secrets::Resolver {
            commands: self.commands.clone(),
            session: self.account_session,
        }));
        let builder = host_owned_presence(Bot::builder().with_backend(store))
            .with_cache_config(cache_config)
            .with_watched_ab_props([
                abprops::web::AURA_PINNED_CHATS_BENEFIT_ACTIVE,
                abprops::web::ENABLE_WEB_CALLING,
                abprops::web::ENABLE_WEB_GROUP_CALLING,
            ]);
        let builder = match crate::proxy::for_whatsapp() {
            Some(proxy) => {
                log::info!("connecting through the proxy {}", proxy.redacted());
                builder
                    .with_transport_factory(crate::proxy::ProxyTransportFactory::new(proxy))
                    .with_http_client(whatsapp_rust::http::UreqHttpClient::with_agent(
                        crate::proxy::agent(),
                    ))
            }
            // Every address the host resolves to is dialed, not only the first
            // one, so a network whose IPv6 does not answer still links over
            // IPv4 (#212).
            None => {
                let builder = builder
                    .with_transport_factory(crate::transport::HappyEyeballsTransportFactory::new());
                // `NO_PROXY` can exempt the connection alone. The library's
                // own client would then skip a proxy it cannot use and fetch
                // media directly.
                if crate::proxy::downloads_blocked() {
                    builder.with_http_client(whatsapp_rust::http::UreqHttpClient::with_agent(
                        crate::proxy::agent(),
                    ))
                } else if let Some(client) = crate::tls::direct_http_client() {
                    builder.with_http_client(client)
                } else {
                    builder
                }
            }
        };
        builder
            // Read by WhatsApp when the device is linked. A device linked
            // earlier keeps what it registered with until it is linked again.
            .with_device_props(linked_device())
            .with_event_handler(UiEvents {
                sender,
                generation: self.privacy.generation,
                session: self.account_session,
            })
            .build()
            .await
    }

    pub(super) async fn stop_bot(&mut self) {
        self.blocklist.invalidate();
        self.client = None;
        // A batch still going belongs to the session that was sending it, and
        // every send is its own task: one can report its tick after this
        // returns, up to the shutdown timeout. With the queue dropped the ack
        // finds nothing to advance, instead of resuming the batch through the
        // session that comes next. Message ids are fresh per send, so an ack
        // can never match a job queued after the stop.
        self.abandon_forwards();
        // Acks belong to the session that sent; the next one never answers.
        self.clear_timer_saving();
        self.awaiting_ack.clear();
        self.early_acks.clear();
        if let Some(handle) = self.handle.take()
            && tokio::time::timeout(Duration::from_secs(5), handle.shutdown())
                .await
                .is_err()
        {
            log::warn!("the WhatsApp connection did not stop in time");
        }
    }

    pub(super) async fn on_logged_out(&mut self) {
        self.stop_chat_export().await;
        self.contact_generation = self.contact_generation.wrapping_add(1);
        self.privacy.generation = self.privacy.generation.wrapping_add(1);
        self.wasa.roots_recovered = true;
        self.wasa.roots_recovering = false;
        self.wasa.bot_failure_resynced = false;
        self.wasa.bot_failure_pending = false;
        self.bot_edit_placeholders.clear();
        self.message_removals_in_flight.clear();
        self.send_turns.clear();
        self.sticker_sends.turns.clear();
        self.sticker_sends.filings.clear();
        self.sticker_sends.uploads.clear();
        // End any call the old account was on before its data is cleared. A runtime left standing
        // would keep running for an account that is gone, hold the next account's calls off, and
        // later write its record into the archive this logout is about to clear.
        self.shutdown_call().await;
        self.edits.latest.clear();
        self.picker.downloads_failed.clear();
        self.picker.clicked.clear();
        self.picker.retried.clear();
        self.picker.arrivals = 0;
        self.stop_bot().await;
        let mut kept = false;
        if let Err(error) = self.archive.clear() {
            log::warn!("could not clear the archive: {error}");
            kept = true;
        }
        let _ = self
            .archive
            .set_meta(wasa_recovery::WASA_ROOTS_RECOVERED, "complete");
        self.lid_to_pn.clear();
        self.contacts.clear();
        self.group_info.requested.clear();
        self.group_info.queue.clear();
        self.group_info.tries.clear();
        self.group_info.retry.clear();
        self.presence.subscribed.clear();
        self.presence.waiting.clear();
        self.read_sync = ReadSync::default();
        self.favorite_chats = Default::default();
        self.poll_sending.clear();
        self.interactive_sending.clear();
        self.poll_history = Default::default();
        self.prefetch.reset_session();
        self.older.late.clear();
        self.older.ids_match = false;
        self.forward_queue = None;
        self.older.pending.clear();
        // No phone is linked to be silent any more.
        self.retract_phone_silence();
        self.pending_avatars.clear();
        // A star request belongs to the account that just left. A task that
        // finishes after logout must not write the next account, whose
        // generations start over.
        self.stars.generation.clear();
        self.archive_requests.clear();
        self.pin_generation.clear();
        self.reactions_sending.clear();
        // Pin answers carry the same session as star answers.
        self.stars.session = self.stars.session.wrapping_add(1);
        // A change or ack sent under the old account belongs to that account:
        // the next one must not inherit it, and a completion it discarded
        // cannot clear the saving state itself, so the interface drops that
        // with the rest of the account's state on logout.
        self.awaiting_ack.clear();
        self.early_acks.clear();
        self.account_session = self.account_session.wrapping_add(1);
        self.group_pictures_sent.clear();
        self.own.pn = None;
        self.own.lid = None;
        self.own.name = None;
        self.own.about = None;
        self.pairing.qr = None;
        self.pairing.code = None;
        self.pairing.phone = None;
        self.set_syncing(false);
        let session = self.dirs.session_db();
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut path = session.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
        let _ = std::fs::remove_dir_all(self.dirs.avatar_cache_dir());
        let _ = std::fs::remove_dir_all(self.dirs.media_cache_dir());
        self.emit(Event::Chats(Vec::new()));
        self.emit_labels();
        self.emit_communities();
        self.emit(Event::Drafts(Vec::new()));
        self.privacy.ready = false;
        self.privacy.confirmed = false;
        self.privacy.snapshot = false;
        self.unarchive.phone = None;
        self.unarchive.phone_unread = false;
        // The next account's phone has said nothing yet.
        self.link_previews.disabled = true;
        self.link_previews.unknown = true;
        self.link_previews.reading = false;
        self.emit(Event::LinkPreviewsDisabled(true));
        // Reads for the unlinked account must not be answered for the next.
        self.withheld_pages.clear();
        self.early.clear();
        // Downloads still running belong to the account that went away.
        self.status_downloads.clear();
        self.privacy.reveal_at = None;
        self.privacy.attempts = 0;
        self.privacy.warned = false;
        self.privacy.recovering = false;
        self.privacy.retry = Instant::now();
        self.emit(Event::ChatsKept(kept));
        self.set_status(LinkStatus::LoggedOut);
        // Recreate the store so the next connection starts linking.
        self.start_bot().await;
    }
}

impl Worker {
    /// Asks for a code that links this device by phone number.
    pub(super) fn pair_with_phone(&mut self, phone: String) {
        let Some(client) = self.client.clone() else {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Not connected to WhatsApp yet").into_owned(),
            ));
            return;
        };
        self.pairing.phone = Some(phone.clone());
        self.pairing.code = None;
        let status = self.unlinked();
        self.set_status(status);
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = client
                .pair_with_code(PairCodeOptions {
                    phone_number: phone,
                    ..Default::default()
                })
                .await
                .map_err(|error| error.to_string());
            let _ = commands.send(Command::PairCode { result });
        });
    }

    /// Shows the pairing code, or why there is none.
    pub(super) fn pair_code_received(&mut self, result: Result<String, String>) {
        match result {
            Ok(code) => {
                self.pairing.code = Some(code);
                let status = self.unlinked();
                self.set_status(status);
            }
            Err(error) => {
                self.pairing.phone = None;
                self.emit(Event::Error(
                    crate::i18n::gettext(self.locale, "Could not link by phone number: {error}")
                        .replace("{error}", &error.to_string()),
                ));
                let status = self.unlinked();
                self.set_status(status);
            }
        }
    }

    /// Unlinks the device remotely and locally.
    pub(super) async fn unlink(&mut self) {
        let answered = if let Some(client) = self.client.clone() {
            // The logged-out event clears this side either way; a
            // phone that never confirmed may still list the device.
            // A link that does not answer must not hold the worker.
            match tokio::time::timeout(Duration::from_secs(15), client.logout()).await {
                Ok(report) => {
                    if let whatsapp_rust::DeregistrationOutcome::Failed { source } =
                        &report.deregistration
                    {
                        log::warn!("the phone did not confirm the unlink: {source}");
                    }
                    true
                }
                Err(_) => {
                    log::warn!("unlinking timed out; clearing this side");
                    false
                }
            }
        } else {
            false
        };
        // The client is dropped by now, so its session can be deleted.
        if !answered {
            self.on_logged_out().await;
        }
    }

    /// Unlinks this account and stops its client, so its folders can go.
    pub(super) async fn remove_account(&mut self) {
        // A link that does not answer must not keep the account:
        // the folders go once the backend stops either way.
        if let Some(client) = self.client.clone()
            && tokio::time::timeout(Duration::from_secs(15), client.logout())
                .await
                .is_err()
        {
            log::warn!("unlinking a removed account timed out");
        }
        self.stop_bot().await;
        // Before the account goes, so its warning does not outlive it.
        self.retract_phone_silence();
        self.emit(Event::AccountRemoved);
    }
}
