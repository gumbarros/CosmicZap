//! Tokio worker for WhatsApp, the archive, attachments, and profile pictures.
//!
//! Messages are archived before reaching the UI. Privacy ids (`@lid`) are
//! canonicalized to phone-number ids as soon as their mapping is known.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot};
use whatsapp_rust::download::MediaType;
use whatsapp_rust::features::PresencePolicy;
use whatsapp_rust::features::message_edit::{
    SecretEncKind, decrypt_secret_encrypted_with_fallback, extract_envelope,
    extract_secret_encrypted,
};
use whatsapp_rust::media::{
    AudioOptions, DocumentOptions, ImageOptions, VideoOptions, audio_message, document_message,
    image_message, video_message,
};
use whatsapp_rust::pair::NATIVE_CAMERA_DEEP_LINK_PREFIX;
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::prelude::{
    Bot, BotHandle, Client, Jid, MessageBuilderExt, MessageExt, MessageField, SendOptions, wa,
};
use whatsapp_rust::send::{PinDuration, RevokeType};
use whatsapp_rust::types::events as wa_events;
use whatsapp_rust::types::message::{AddressingMode, EncMediaType, MessageInfo, MessageSource};
use whatsapp_rust::types::presence::{ChatActivity, PresenceStatus, ReceiptType};
use whatsapp_rust::upload::UploadOptions;
use whatsapp_rust::wacore::download::{DownloadWriter, Downloadable};
use whatsapp_rust::wacore::history_sync::{HistorySyncStream, MAX_DECOMPRESSED};
use whatsapp_rust::wacore::iq::abprops;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::wacore_binary::jid::JidExt;
use whatsapp_rust::waproto::protobuf::Message as _;
use whatsapp_rust::{MediaRetryResult, MediaReuploadRequest};

mod archive_chats;
mod blocking;
mod bot_names;
mod bot_replies;
mod calls;
#[cfg(test)]
mod catch_up_bench;
mod channel_pictures;
mod chat_export;
mod chat_settings;
mod contact_names;
mod device_store;
mod disappearing;
mod download_folders;
mod early_events;
use early_events::WaitingReaction;
mod account_privacy;
mod avatars;
mod backfills;
mod chats;
mod commands;
mod communities;
mod connection;
mod contacts;
mod downloads;
mod editing;
mod events;
mod failures;
mod favorite_chats;
mod file_dialogs;
#[cfg(any(test, feature = "test-support"))]
pub(super) mod fixture;
mod forwarding;
mod gifs;
mod group_admin;
mod group_invites;
mod groups;
mod history;
mod identity;
mod ingest;
mod interactive;
mod labels;
mod link_preview;
mod link_preview_setting;
mod link_watch;
mod live_location;
mod media_paths;
mod mentions;
mod message_secrets;
mod new_group;
mod outgoing;
mod pages;
mod parse;
mod parse_history;
mod phone_history;
mod picture_editor;
mod pins;
mod poll_history;
mod polls;
mod prefetch;
mod presence;
mod reactions;
mod receipts;
mod removals;
mod send_media;
mod sending;
mod sounds;
mod star_recovery;
mod stars;
mod statuses;
mod sticker_maker_commands;
mod sticker_pace;
mod sticker_packs;
mod sticker_picker;
mod stickers;
mod transfers;
mod updates;
mod uploads;
mod wasa_recovery;
#[cfg(test)]
mod write_batching;

use account_privacy::*;
use avatars::*;
use failures::*;
use forwarding::*;
#[cfg(test)]
use gifs::*;
use live_location::*;
use media_paths::*;
use outgoing::*;
use parse::*;
use parse_history::*;
use phone_history::*;
#[cfg(test)]
use presence::*;
use receipts::*;
use removals::*;
use transfers::*;
use uploads::*;

use super::PAGE;
use super::{
    Command, Event, GroupEdit, LinkStatus, MessageRemovalOutcome, Refusal, SendTurn, Unsent, Waker,
    read_sync::ReadSync,
};
use crate::archive::Archive;
use crate::model::UploadGate;
use crate::model::{
    ATTACHMENT_DOWNLOAD_LIMIT, Chat, ChatId, ChatKind, Contact, Content, Delivery, Gif, GifError,
    GifPage, LIVE_LOCATION_LIMIT, LinkPreview, Media, MentionRef, Message, Quoted, Reaction,
};
use crate::paths::AccountDirs;
use crate::privacy::{self, PrivacyChoice, PrivacyKind};

/// Delay after the last history chunk before sync is complete.
const SYNC_QUIET: Duration = Duration::from_secs(20);

/// Whether a history chunk of `sync_type` is the chat history a fresh link
/// waits for, and so earns the "Loading chat history" banner.
///
/// Only the bootstrap, recent and full chunks carry it. The phone also sends
/// status, push-name and non-blocking chunks (`INITIAL_STATUS_V3`,
/// `PUSH_NAME`, `NON_BLOCKING_DATA`) after an ordinary reconnect, and none
/// has a progress figure, so each one held the banner up for the whole
/// [`SYNC_QUIET`] and kept notifications quiet on every start. They are
/// still filed; they just do not say history is loading.
fn loads_chat_history(sync_type: i32) -> bool {
    /// `INITIAL_BOOTSTRAP`, `FULL` and `RECENT` in `HistorySync.HistorySyncType`.
    const CHAT_HISTORY: [i32; 3] = [0, 2, 3];
    CHAT_HISTORY.contains(&sync_type)
}
/// Sticker download batch size for the picker.
const STICKER_FETCH_LIMIT: usize = 40;
/// Picker stickers that arrive between two refreshes of its shelves while
/// more are still on their way. The backlog is paced, two at a time and
/// slower after a rate limit, so waiting for all of it left the shelves
/// stale for minutes; refreshing on every arrival reshuffled Recent under
/// the reader (#165).
const SHELF_REFRESH_EVERY: usize = 4;
/// How many starred messages the list shows.
const STARRED_LIMIT: usize = 200;

/// WhatsApp keeps at most three pinned chats without WhatsApp Plus, and
/// replaces an existing pin on the phone when a linked device adds a fourth.
pub const PINNED_CHATS: usize = 3;
/// WhatsApp Plus raises the limit to twenty.
pub const PLUS_PINNED_CHATS: usize = 20;

/// Seven days: fallback pin length when a synced pin carries no duration.
const PIN_SECS: i64 = crate::model::PinDuration::Days7.secs();

fn wire_pin_duration(duration: crate::model::PinDuration) -> PinDuration {
    match duration {
        crate::model::PinDuration::Hours24 => PinDuration::Hours24,
        crate::model::PinDuration::Days7 => PinDuration::Days7,
        crate::model::PinDuration::Days30 => PinDuration::Days30,
    }
}
/// Says in the log whether WhatsApp lets this device start calls, and group
/// calls in particular. WhatsApp Web shows group calling only while the server
/// turns on `enable_web_group_calling` for the account, and a group offer from
/// a device it is off for is refused with 427 ("group call not enabled"). Two
/// flags, no personal data; asked like the pin limit, for want of an event.
fn spawn_calling_gate_log(client: Arc<Client>) {
    tokio::spawn(async move {
        for _ in 0..30 {
            let calling = client
                .ab_prop_enabled(abprops::web::ENABLE_WEB_CALLING)
                .await;
            let group = client
                .ab_prop_enabled(abprops::web::ENABLE_WEB_GROUP_CALLING)
                .await;
            if let (Some(calling), Some(group)) = (calling, group) {
                log::info!("[CALL] web calling enabled={calling} group calling enabled={group}");
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        log::info!("[CALL] web calling flags never arrived");
    });
}

/// Reports how many chats this account may pin. The AB props arrive shortly
/// after connecting and there is no event for them, so this polls briefly.
fn spawn_pin_limit_check(
    client: Arc<Client>,
    events: std::sync::mpsc::Sender<Event>,
    waker: Waker,
) {
    tokio::spawn(async move {
        for _ in 0..30 {
            if let Some(plus) = client
                .ab_prop_enabled(abprops::web::AURA_PINNED_CHATS_BENEFIT_ACTIVE)
                .await
            {
                let limit = if plus {
                    PLUS_PINNED_CHATS
                } else {
                    PINNED_CHATS
                };
                let _ = events.send(Event::PinLimit(limit));
                waker.wake();
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

/// A sticker file's size and modification time, with the emojis read from it.
type EmojiStamp = ((u64, Option<std::time::SystemTime>), Vec<String>);

/// Downloadable recent sticker from the phone.
struct PhoneSticker(wa::StickerMetadata);

impl Downloadable for PhoneSticker {
    fn direct_path(&self) -> Option<&str> {
        self.0.direct_path.as_deref()
    }

    fn media_key(&self) -> Option<&[u8]> {
        self.0.media_key.as_deref()
    }

    fn file_enc_sha256(&self) -> Option<&[u8]> {
        self.0.file_enc_sha256.as_deref()
    }

    fn file_sha256(&self) -> Option<&[u8]> {
        self.0.file_sha256.as_deref()
    }

    fn file_length(&self) -> Option<u64> {
        self.0.file_length
    }

    fn app_info(&self) -> MediaType {
        MediaType::Sticker
    }
}

/// The number WhatsApp has an account under, from its answer to a registration check, for the
/// chat to open under. It can differ from the number typed: many Brazilian mobiles are still
/// registered without the ninth digit their numbers gained later, and a chat opened under the
/// typed form reaches nobody. The typed number stands when the answer names no phone number,
/// such as a privacy id with none disclosed.
fn registered_number(typed: &str, jid: &Jid, pn_jid: Option<&Jid>) -> String {
    [Some(jid), pn_jid]
        .into_iter()
        .flatten()
        .find(|jid| {
            jid.is_pn() && !jid.user.is_empty() && jid.user.bytes().all(|b| b.is_ascii_digit())
        })
        .map_or_else(|| typed.to_owned(), |jid| jid.user.to_string())
}

/// What the server is told about this device when it is linked.
///
/// It is the browser row of the two shapes WhatsApp Web registers with (see
/// `wacore::store::device::DEVICE_PROPS`): `CHROME`, without a full history
/// backfill. The rest of the payload already says `WEB` in a `WEB_BROWSER`, so
/// any other platform would contradict it. Only the operating system's family
/// is named: no application name, application version or hostname leaves the
/// computer. The phone lists the device as a browser on that system.
fn linked_device() -> DevicePropsOverride {
    DevicePropsOverride::new()
        .with_os("Linux")
        .with_platform_type(wa::device_props::PlatformType::CHROME)
}

/// What a scan does with the commands queued behind it.
struct BehindASearch {
    /// The newest search typed while the scan ran, dropped when the queue
    /// ends the worker.
    pending: Option<String>,
    /// The other commands, in the order they arrived.
    run: Vec<Command>,
    /// A shutdown is waiting behind them.
    shutdown: bool,
    /// The account is being removed behind them.
    removed: bool,
}

/// Sorts what was queued behind a running scan: the newest search replaces
/// the older ones, the other commands keep their order, and a shutdown is
/// reported last so running them cannot be skipped by it. A queue that ends
/// the worker takes the scan with it, since the window joins it while it
/// would run.
fn behind_a_search(queued: Vec<Command>) -> BehindASearch {
    let mut sorted = BehindASearch {
        pending: None,
        run: Vec::new(),
        shutdown: false,
        removed: false,
    };
    for command in queued {
        match command {
            Command::SearchMessages { query } => sorted.pending = Some(query),
            Command::Shutdown => {
                sorted.shutdown = true;
                break;
            }
            Command::RemoveAccount => {
                sorted.removed = true;
                sorted.run.push(Command::RemoveAccount);
            }
            other => sorted.run.push(other),
        }
    }
    if sorted.shutdown || sorted.removed {
        sorted.pending = None;
    }
    sorted
}

/// Keeps a setting that arrived while the archive was locked, in place of an
/// older value of the same one. The window sends these only at start and on a
/// change, so one dropped here would stay lost until a restart (#1472).
/// Anything else needs the archive and is dropped.
fn keep_locked_setting(kept: &mut VecDeque<Command>, command: Command) {
    if matches!(
        command,
        Command::SetDownloadFolder(_) | Command::SetKeepChatsArchived(_)
    ) {
        kept.retain(|older| std::mem::discriminant(older) != std::mem::discriminant(&command));
        kept.push_back(command);
    }
}

/// The next command: those queued before the link started come first, in their order.
async fn next_command(
    early: &mut VecDeque<Command>,
    inbox: &mut mpsc::UnboundedReceiver<Command>,
) -> Option<Command> {
    match early.pop_front() {
        Some(command) => Some(command),
        None => inbox.recv().await,
    }
}

/// Runs the protocol worker, receiving commands and waking the interface for emitted events.
pub async fn run(
    dirs: AccountDirs,
    locale: crate::i18n::Locale,
    events: std::sync::mpsc::Sender<Event>,
    commands: mpsc::UnboundedSender<Command>,
    mut inbox: mpsc::UnboundedReceiver<Command>,
    waker: Waker,
) {
    // The interface's language, from before there is a worker to keep it: an
    // archive that will not open is reported in it too.
    let mut locale = locale;
    // The devices picked in Settings can arrive while the archive is still locked; the newest is
    // kept for the worker built once it opens, since the window sends it only at start and on a
    // change.
    let mut preferred_devices = crate::settings::DevicePreferences::default();
    // Likewise the window's other settings, handed to the worker first.
    let mut locked_settings = VecDeque::new();
    let archive = loop {
        let path = dirs.archive_db();
        let opened = tokio::task::spawn_blocking(move || Archive::open(&path)).await;
        match opened {
            Ok(Ok(archive)) => break archive,
            result => {
                let error = match result {
                    Ok(Err(error)) => archive_failure(locale, &error),
                    Err(_) => {
                        crate::i18n::gettext(locale, "Archive unlock worker failed").into_owned()
                    }
                    Ok(Ok(_)) => unreachable!(),
                };
                log::error!("could not unlock the message archive: {error}");
                let _ = events.send(Event::Link(LinkStatus::Failed(error)));
                waker.wake();
                // Do not connect with a disposable archive: history is replayed
                // only once and would be lost if the keyring were locked.
                loop {
                    match inbox.recv().await {
                        Some(Command::Reconnect) => break,
                        Some(Command::StartOverArchive) => {
                            match set_aside_unreadable_archive(&dirs) {
                                Ok(kept) => log::warn!(
                                    "set aside an unreadable archive as {}",
                                    kept.file_name().unwrap_or_default().to_string_lossy()
                                ),
                                Err(error) => {
                                    let _ = events.send(Event::Link(LinkStatus::Failed(
                                        crate::i18n::gettext(
                                            locale,
                                            "Could not set the old archive aside: {error}",
                                        )
                                        .replace("{error}", &error.to_string()),
                                    )));
                                    waker.wake();
                                    continue;
                                }
                            }
                            break;
                        }
                        Some(Command::Shutdown) | None => return,
                        // No worker exists yet to keep it.
                        Some(Command::SetLocale(told)) => locale = told,
                        Some(Command::SetPreferredDevices(devices)) => preferred_devices = devices,
                        // Read when the link starts, so it needs no worker.
                        Some(Command::SetProxy(setting)) => crate::proxy::configure(&setting),
                        Some(command) => keep_locked_setting(&mut locked_settings, command),
                    }
                }
            }
        }
    };
    // Before anything imports a chat's sound: follow a moved state folder and
    // delete the copies no chat names. Files of the person's own, saved by
    // releases before these copies, are copied off this path.
    crate::sounds::tidy_chat_sounds(&archive, &dirs.state);
    let _ = commands.send(Command::AdoptChatSounds);
    // Commands sent while the archive opened stay queued in their order, but the devices picked in
    // Settings apply before the link starts: a call can ring before the queue is read.
    let mut early: VecDeque<Command> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
    if let Some(devices) = newest_device_preferences(&early) {
        preferred_devices = devices;
    }
    // Older than anything still queued, so a later change wins.
    locked_settings.append(&mut early);
    let mut early = locked_settings;
    let (wa_sender, wa_events) = mpsc::unbounded_channel();
    let privacy_confirmed = archive
        .meta("chat_privacy_ready_v1")
        .ok()
        .flatten()
        .as_deref()
        == Some("complete");
    // Only an archive filled before lock state was mirrored needs its lock
    // state rebuilt from a snapshot; a new link receives it with the first sync.
    let privacy_snapshot =
        !privacy_confirmed && archive.chats().is_ok_and(|chats| !chats.is_empty());
    // A new link receives the phone's favorites and its "Keep chats archived"
    // with its first sync; only an archive filled before CosmicZap followed
    // them needs them replayed.
    let replayed = [
        stickers::FAVORITES_RECOVERED,
        stickers::UNARCHIVE_SETTING_RECOVERED,
    ];
    let favorites_recovered = replayed
        .iter()
        .all(|key| archive.meta(key).ok().flatten().as_deref() == Some("complete"))
        || (archive.chats().is_ok_and(|chats| chats.is_empty()) && {
            // Every key is written, so one failure does not leave the other
            // unrecorded.
            let mut recorded = true;
            for key in replayed {
                if let Err(error) = archive.set_meta(key, "complete") {
                    log::warn!("could not record the chat settings replay: {error}");
                    recorded = false;
                }
            }
            recorded
        });
    // The phone's own setting, read before the archive moves into the worker.
    let (phone_unarchive_chats, phone_unarchive_unread) = match archive.unarchive_chats() {
        Ok(setting) => (setting, false),
        Err(error) => {
            log::warn!("could not read the phone's Keep chats archived: {error}");
            (None, true)
        }
    };
    let (link_previews_disabled, link_previews_unknown) =
        link_preview_setting::link_previews_at_start(archive.link_previews_disabled());
    // Likewise only contacts synced before first names were kept lack them.
    let first_names_recovered = archive
        .meta(contact_names::FIRST_NAMES_RECOVERED)
        .ok()
        .flatten()
        .as_deref()
        == Some("complete")
        || (archive.chats().is_ok_and(|chats| chats.is_empty())
            && archive
                .set_meta(contact_names::FIRST_NAMES_RECOVERED, "complete")
                .is_ok());
    // Only stars synced before CosmicZap followed them were consumed unseen.
    let stars_recovered = archive
        .meta(star_recovery::STARS_RECOVERED)
        .ok()
        .flatten()
        .as_deref()
        == Some("complete")
        || (archive.chats().is_ok_and(|chats| chats.is_empty())
            && archive
                .set_meta(star_recovery::STARS_RECOVERED, "complete")
                .is_ok());
    // Accounts linked before WASA root persistence advanced regular_high past
    // `wasa_root_secret`; replay once so incoming Muse replies can decrypt.
    let wasa_roots_recovered = archive
        .meta(wasa_recovery::WASA_ROOTS_RECOVERED)
        .ok()
        .flatten()
        .as_deref()
        == Some("complete")
        || (archive.chats().is_ok_and(|chats| chats.is_empty())
            && archive
                .set_meta(wasa_recovery::WASA_ROOTS_RECOVERED, "complete")
                .is_ok());
    let mut worker = Worker {
        cache_drops_after_commit: Default::default(),
        locale,
        privacy_ready: privacy_confirmed,
        privacy_confirmed,
        privacy_snapshot,
        privacy_reveal_at: (!privacy_confirmed).then(|| Instant::now() + PRIVACY_GRACE),
        privacy_attempts: 0,
        privacy_warned: false,
        privacy_recovering: false,
        privacy_generation: 0,
        blocklist: Default::default(),
        message_removals_in_flight: HashSet::new(),
        contact_generation: 0,
        privacy_retry: Instant::now(),
        star_generation: HashMap::new(),
        star_session: 0,
        archive_requests: HashMap::new(),
        archive_sequence: 0,
        account_session: 0,
        communities_refresh_generation: 0,
        early_acks: HashMap::new(),
        pin_generation: HashMap::new(),
        reactions_sending: HashMap::new(),
        withheld_pages: Vec::new(),
        dirs,
        events,
        commands,
        waker,
        archive,
        client: None,
        handle: None,
        call: None,
        phone_only_calls: Vec::new(),
        call_devices: crate::calls::DeviceList::default(),
        preferred_devices,
        wa_sender,
        me_pn: None,
        me_lid: None,
        me_name: None,
        me_about: None,
        lid_to_pn: HashMap::new(),
        contacts: HashMap::new(),
        status: LinkStatus::Starting,
        pairing_phone: None,
        pair_code: None,
        qr: None,
        syncing: false,
        sync_deadline: None,
        group_info_requested: HashSet::new(),
        leave_generation: HashMap::new(),
        subject_generation: HashMap::new(),
        settings_generation: HashMap::new(),
        group_pictures_sent: HashMap::new(),
        description_generation: HashMap::new(),
        group_info_generation: HashMap::new(),
        edits: HashMap::new(),
        edit_sequence: 0,
        group_info_queue: std::collections::VecDeque::new(),
        group_info_tries: HashMap::new(),
        group_info_retry: Vec::new(),
        presence_subscribed: HashSet::new(),
        presence_waiting: HashSet::new(),
        download_folder: None,
        cleaned_download_folders: HashSet::new(),
        keep_chats_archived: true,
        phone_unarchive_chats,
        phone_unarchive_unread,
        link_previews_disabled,
        link_previews_unknown,
        link_previews_reading: false,
        preview_fetch: None,
        online_wanted: false,
        online_changed: Instant::now(),
        online_sent: None,
        presence_in_flight: false,
        presence_refresh_pending: false,
        presence_generation: 0,
        channel_list_generation: 0,
        pending_older: HashMap::new(),
        older_warned: HashSet::new(),
        phone_silence_shown: false,
        pending_avatars: HashMap::new(),
        channel_pictures: Default::default(),
        sticker_fetches: HashSet::new(),
        sticker_downloads: HashSet::new(),
        recent_hashes: HashMap::new(),
        emoji_cache: HashMap::new(),
        favorite_fetches: HashSet::new(),
        sticker_pace: Default::default(),
        sticker_failed: HashSet::new(),
        sticker_download_failed: HashSet::new(),
        sticker_resume: false,
        sticker_clicked: HashSet::new(),
        sticker_retried: HashSet::new(),
        sticker_arrivals: 0,
        favorites_pushing: false,
        favorites_again: false,
        favorites_recovered,
        favorites_recovering: false,
        first_names_recovered,
        first_names_recovering: false,
        bot_names_asked: HashSet::new(),
        stars_recovered,
        stars_recovering: false,
        wasa_roots_recovered,
        wasa_roots_recovering: false,
        wasa_bot_failure_resynced: false,
        wasa_bot_failure_pending: false,
        bot_edit_placeholders: HashMap::new(),
        downloads: HashSet::new(),
        status_downloads: HashSet::new(),
        read_sync: ReadSync::default(),
        favorite_chats: Default::default(),
        poll_decrypting: 0,
        poll_history: Default::default(),
        poll_sending: HashSet::new(),
        prefetch: prefetch::State::default(),
        chat_export: chat_export::State::default(),
        older_serial: 0,
        late_older: VecDeque::new(),
        older_ids_match: false,
        interactive_sending: HashMap::new(),
        awaiting_ack: HashMap::new(),
        send_turns: HashMap::new(),
        sticker_turns: HashMap::new(),
        sticker_filings: HashMap::new(),
        sticker_uploads: HashMap::new(),
        receipts_watch: None,
        receipts_pruned: Instant::now(),
        early: Default::default(),
        link_watch: Default::default(),
        forward_queue: None,
    };
    worker.load_state();
    worker.backfill();
    worker.backfill_group_invites();
    worker.backfill_wrapped_stickers();
    worker.backfill_extended_polls();
    worker.backfill_media_albums();
    worker.backfill_video_notes();
    worker.backfill_view_once();
    worker.backfill_motion_photos();
    worker.backfill_hd_copies();
    worker.backfill_group_status_mentions();
    worker.backfill_interactive();
    worker.adopt_broadcast_lists();
    worker.relocate_media();
    discard_attachment_staging(&worker.dirs.media_cache_dir());
    discard_attachment_staging(&worker.dirs.sticker_cache_dir());
    // Saved stickers are user data, but an interrupted download's staging
    // file never is: a favourite fetched when the process died would
    // otherwise stay there forever, this folder having no other sweep.
    discard_attachment_staging(&worker.dirs.saved_sticker_dir());
    worker.start_bot().await;
    let mut wa_events = wa_events;
    let mut tick = tokio::time::interval(link_watch::CHECK_INTERVAL);
    'commands: loop {
        let deadline = worker.sync_deadline;
        // Cloned before the select so its branches never borrow the worker: a live call is the only
        // thing that gives either of these a receiver.
        let mut call_events = worker.call.as_ref().map(|runtime| runtime.events.clone());
        let mut call_frames = worker
            .call
            .as_ref()
            .and_then(|runtime| runtime.frames.clone());
        tokio::select! {
            command = next_command(&mut early, &mut inbox) => {
                match command {
                    Some(Command::Shutdown) | None => break,
                    Some(Command::SearchMessages { query }) => {
                        // Scanning the archive takes seconds, and everything
                        // else the worker does waits behind it: keep only the
                        // newest query the reader typed, so one scan replaces
                        // the queue. Commands that are not searches run first,
                        // in the order they arrived, and the inbox is read
                        // again afterwards, since a retained command can wait
                        // on the network while the reader types.
                        let mut queued = vec![Command::SearchMessages { query }];
                        let mut pending = None;
                        let mut removed = false;
                        loop {
                            queued.extend(early.drain(..));
                            queued.extend(std::iter::from_fn(|| inbox.try_recv().ok()));
                            if queued.is_empty() {
                                break;
                            }
                            let BehindASearch {
                                pending: newest,
                                run,
                                shutdown,
                                removed: gone,
                            } = behind_a_search(std::mem::take(&mut queued));
                            // The removal outlives the pass that reported it:
                            // the logout before it can take a while, and a
                            // search typed meanwhile must not scan the account
                            // the window is waiting to join.
                            removed |= gone;
                            pending = if removed { None } else { newest.or(pending) };
                            // A shutdown behind the search still runs the
                            // commands queued before it: quitting must not
                            // lose a draft.
                            for next in run {
                                worker.handle_command(next).await;
                            }
                            if shutdown {
                                break 'commands;
                            }
                        }
                        if let Some(query) = pending {
                            worker.handle_command(Command::SearchMessages { query }).await;
                        }
                    }
                    Some(command) => worker.handle_command(command).await,
                }
            }
            Some(event) = wa_events.recv() => worker.runtime_events(event, &mut wa_events).await,
            Some(event) = async {
                match call_events.as_mut() {
                    Some(events) => events.recv().await.ok(),
                    None => std::future::pending().await,
                }
            } => worker.call_runtime(event),
            Some(tick) = async {
                match call_frames.as_mut() {
                    Some(frames) => frames.recv().await.ok(),
                    None => std::future::pending().await,
                }
            } => worker.call_frame(tick),
            _ = async {
                match deadline {
                    Some(deadline) => tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                worker.sync_deadline = None;
                worker.set_syncing(false);
                worker.emit_chats();
            }
            _ = tick.tick() => {
                worker.watch_link();
                worker.reveal_unconfirmed_after_grace();
                worker.settle_presence();
                worker.refresh_legacy_preferences();
                worker.expire_older_requests();
                worker.retry_avatars();
                worker.pump_group_info();
                worker.pump_favorite_stickers();
                worker.resume_sticker_fetches();
                worker.pump_read_sync();
                worker.pump_favorite_chats();
                worker.pump_poll_votes();
                worker.pump_poll_history();
                worker.pump_prefetch();
                worker.expire_timer_acks();
                worker.prune_waiting_receipts();
                worker.reconcile_call().await;
            }
        }
    }
    worker.stop_chat_export().await;
    worker.shutdown_call().await;
    worker.settle_sticker_uploads();
    worker.stop_bot().await;
}

impl Worker {
    /// Handles `first` and the events already waiting behind it, up to
    /// `EVENT_BATCH` or `EVENT_BATCH_TIME`, with their archive writes
    /// committed together. A first sync brings thousands of deletions and
    /// chat changes at once, and each committed alone rewrote the same
    /// pages (#839).
    async fn runtime_events(
        &mut self,
        first: RuntimeEvent,
        waiting: &mut mpsc::UnboundedReceiver<RuntimeEvent>,
    ) {
        let mut batched = self.open_batch();
        self.runtime_event_in_batch(first, &mut batched).await;
        let started = Instant::now();
        for _ in 1..EVENT_BATCH {
            if started.elapsed() >= EVENT_BATCH_TIME {
                break;
            }
            let Ok(event) = waiting.try_recv() else {
                break;
            };
            self.runtime_event_in_batch(event, &mut batched).await;
        }
        self.close_batch(batched);
    }

    async fn runtime_event_in_batch(&mut self, event: RuntimeEvent, batched: &mut bool) {
        let logout = matches!(
            &event,
            RuntimeEvent::WhatsApp { session, event }
                if *session == self.account_session
                    && matches!(event.as_ref(), wa_events::Event::LoggedOut(_))
        );
        if logout {
            // Do not start a new phone link inside a batch that can undo the old
            // link's archive wipe after the new device store has been opened.
            self.close_batch(std::mem::take(batched));
        }
        self.runtime_event(event).await;
        if logout {
            *batched = self.open_batch();
        }
    }

    /// Handles one event from the protocol runtime.
    async fn runtime_event(&mut self, event: RuntimeEvent) {
        match event {
            RuntimeEvent::WhatsApp { session, event } => {
                self.whatsapp_event(session, event).await;
            }
            RuntimeEvent::MessageRemoval { generation, event } => {
                self.handle_session_deletion(generation, event).await;
            }
            RuntimeEvent::PreferencesRecovered {
                generation,
                locks,
                complete,
            } => {
                self.preferences_recovered(generation, locks, complete);
            }
            RuntimeEvent::FavoriteChatsRead {
                generation,
                complete,
            } => {
                self.favorite_chats_read(generation, complete);
            }
            RuntimeEvent::LinkPreviewsRead {
                generation,
                complete,
            } => {
                self.link_previews_read(generation, complete);
            }
            RuntimeEvent::PresenceSent {
                generation,
                online,
                succeeded,
            } => self.presence_sent(generation, online, succeeded),
            RuntimeEvent::PresenceNotSubscribed { chat } => {
                // Only a request already made can fail; an unlink since then
                // forgot it.
                if self.presence_subscribed.remove(&chat) {
                    self.presence_waiting.insert(chat);
                }
            }
        }
    }
}

/// The most runtime events that commit their archive writes together, and
/// the longest a batch keeps the interface's commands waiting.
const EVENT_BATCH: usize = 500;
const EVENT_BATCH_TIME: Duration = Duration::from_millis(250);

enum RuntimeEvent {
    /// A callback from a connection's event handler, under the session that
    /// started it.
    WhatsApp {
        session: u64,
        event: Arc<wa_events::Event>,
    },
    MessageRemoval {
        generation: u64,
        event: Arc<wa_events::Event>,
    },
    PresenceSent {
        generation: u64,
        online: bool,
        succeeded: bool,
    },
    /// A contact's presence could not be asked for.
    PresenceNotSubscribed { chat: ChatId },
    PreferencesRecovered {
        generation: u64,
        locks: bool,
        complete: bool,
    },
    /// The one-time read of the phone's favorite chats finished.
    FavoriteChatsRead { generation: u64, complete: bool },
    /// The one-time read of the phone's link preview setting finished.
    LinkPreviewsRead { generation: u64, complete: bool },
}

/// Renames an archive whose key is gone, with its SQLite side files, and
/// removes the linked session so the next link replays history into a new
/// archive. Nothing is deleted from the archive: restoring the original
/// keyring and renaming the file back recovers it.
fn set_aside_unreadable_archive(dirs: &AccountDirs) -> std::io::Result<PathBuf> {
    let archive = dirs.archive_db();
    let stamp = jiff::ZonedDateTime::now()
        .strftime("%Y%m%d-%H%M%S")
        .to_string();
    let kept = archive.with_file_name(format!("{}{stamp}.db", crate::sounds::SET_ASIDE_ARCHIVE));
    std::fs::rename(&archive, &kept)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut from = archive.clone().into_os_string();
        from.push(suffix);
        let mut to = kept.clone().into_os_string();
        to.push(suffix);
        match std::fs::rename(&from, &to) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    let session = dirs.session_db();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut path = session.clone().into_os_string();
        path.push(suffix);
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(kept)
}

/// The window owns every presence transition (#461). Left at the default
/// `Automatic` policy, the client announces "available" whenever it connects
/// or the push name syncs, so an account whose window sits in the tray still
/// shows online and the phone holds back its own notifications. CosmicZap
/// announces through `Command::SetOnline` instead.
///
/// Public so the integration test in `tests/presence.rs` drives the same
/// builder step `start_bot` uses.
pub fn host_owned_presence<B, T, H, R>(
    builder: whatsapp_rust::bot::BotBuilder<B, T, H, R>,
) -> whatsapp_rust::bot::BotBuilder<B, T, H, R> {
    builder.with_presence_policy(PresencePolicy::Manual)
}

struct UiEvents {
    sender: mpsc::UnboundedSender<RuntimeEvent>,
    generation: u64,
    /// The account session this connection belongs to: its events reach the
    /// worker only while that session is still the worker's.
    session: u64,
}

impl wa_events::EventHandler for UiEvents {
    fn handle_event(&self, event: Arc<wa_events::Event>) {
        let event = if matches!(
            event.as_ref(),
            wa_events::Event::DeleteMessageForMeUpdate(_)
        ) {
            RuntimeEvent::MessageRemoval {
                generation: self.generation,
                event,
            }
        } else {
            RuntimeEvent::WhatsApp {
                session: self.session,
                event,
            }
        };
        let _ = self.sender.send(event);
    }
}

/// A transcript read whose answer was withheld with the rest of the private
/// content, to be read again once content is shown.
#[derive(Clone, Debug, PartialEq)]
enum WithheldPage {
    /// `Command::LoadChat`.
    Page(ChatId, Option<super::PageKey>),
    /// `Command::LoadUntil`.
    Until(ChatId, String, super::PageKey),
    /// `Command::ListChatShared`, with its request.
    Media(ChatId, u64),
}

/// See `Worker::edits`.
#[derive(Default)]
struct EditGenerations {
    sent: u64,
    applied: u64,
}

#[derive(Clone, Copy)]
struct FileSendOptions {
    documents: bool,
    view_once: bool,
}

/// What a server ack settles.
#[derive(Clone)]
enum AwaitingAck {
    /// One of our sent messages, not yet placed at the server's time.
    Message(ChatId),
    /// A direct disappearing-timer change, not yet accepted.
    Timer(disappearing::TimerAck),
}

/// Our own reaction to one message while it is on its way out.
struct SendingReaction {
    /// The reaction WhatsApp has from us, empty for none.
    confirmed: String,
    /// The one being sent.
    sending: String,
    /// The latest one chosen since, to send after it.
    next: Option<String>,
}

struct Worker {
    /// Cached files whose removal waits for the open archive batch to
    /// commit: should it roll back, their messages still point at them.
    cache_drops_after_commit: std::sync::Mutex<Vec<std::path::PathBuf>>,
    /// The language of the words the worker itself shows the person: file
    /// dialog titles and failure texts. The interface's, sent at start and
    /// whenever the setting changes.
    locale: crate::i18n::Locale,
    /// Private content may reach the UI.
    privacy_ready: bool,
    /// Phone lock state is known to be mirrored in the archive.
    privacy_confirmed: bool,
    /// Lock state must be rebuilt from a snapshot rather than caught up.
    privacy_snapshot: bool,
    /// When content is shown even though lock state is still unconfirmed.
    privacy_reveal_at: Option<Instant>,
    privacy_attempts: u32,
    privacy_warned: bool,
    privacy_recovering: bool,
    privacy_generation: u64,
    blocklist: crate::blocking::Blocklist,
    /// Serializes requests for one message, including across privacy-id mapping.
    message_removals_in_flight: HashSet<(ChatId, String)>,
    contact_generation: u64,
    privacy_retry: Instant,
    /// Latest star or unstar attempt per message. A finished request whose
    /// generation is older than this is dropped.
    star_generation: HashMap<(String, String), u64>,
    /// The account the star requests in flight belong to. A task that keeps
    /// the client of the account that left can finish after the next one has
    /// linked, and the per-message generations start over there, so the
    /// session has to be checked as well.
    star_session: u64,
    archive_requests: HashMap<ChatId, u64>,
    archive_sequence: u64,
    /// Latest pin or unpin attempt per message. A finished request whose
    /// generation is older than this is dropped.
    pin_generation: HashMap<(String, String), u64>,
    /// Our reactions on their way out, by chat and message.
    reactions_sending: HashMap<(String, String), SendingReaction>,
    /// Transcript pages asked for while private content was withheld. Their
    /// answers never reached the interface, which still waits for them, so
    /// they are read again once content is shown (#180).
    withheld_pages: Vec<WithheldPage>,
    read_sync: ReadSync,
    /// Sending favorite chats to the phone, and reading its list once.
    favorite_chats: favorite_chats::FavoriteChats,
    poll_decrypting: usize,
    poll_history: poll_history::Requests,
    poll_sending: HashSet<(ChatId, String)>,
    interactive_sending: HashMap<(ChatId, String), String>,
    /// Everything WhatsApp has not acknowledged yet, by id: our sent messages,
    /// whose first ack's server time replaces their local stamp, and direct
    /// disappearing-timer changes, which are written only once accepted.
    awaiting_ack: HashMap<String, AwaitingAck>,
    /// Per chat, resolved when the attachment queued last has gone out.
    send_turns: HashMap<ChatId, oneshot::Receiver<()>>,
    /// Stickers keep their own line, so one never waits behind a video.
    sticker_turns: HashMap<ChatId, oneshot::Receiver<()>>,
    /// Per chat, resolved once the sticker picked last is in the chat, so
    /// bubbles show in click order even when a later one is read sooner.
    sticker_filings: HashMap<ChatId, oneshot::Receiver<()>>,
    /// Stickers shown in a chat but not handed to the send yet, by message id.
    sticker_uploads: HashMap<String, ChatId>,
    /// The group message whose "Message info" is open.
    receipts_watch: Option<(ChatId, String)>,
    /// When receipts that never found their message were last dropped.
    receipts_pruned: Instant,
    /// The phone's reads and reactions waiting for their message.
    early: early_events::EarlyEvents,
    /// Notices a link that stays open after a sleep but carries nothing.
    link_watch: link_watch::LinkWatch,
    /// Serial background phone-history prefetch.
    prefetch: prefetch::State,
    chat_export: chat_export::State,
    /// Numbers phone-history requests, so a send result or a late answer is
    /// matched to the request it belongs to rather than to whichever request
    /// the chat has now.
    older_serial: u64,
    /// Requests that timed out but whose answer may still arrive, oldest
    /// first and bounded. A late answer is matched to one of these instead of
    /// being taken for a newer request of the same chat.
    late_older: VecDeque<LateOlder>,
    /// Whether an answer has carried the id of the request it answers. Until
    /// one has, an answer with an unknown id is still matched by its chat.
    older_ids_match: bool,
    dirs: AccountDirs,
    events: std::sync::mpsc::Sender<Event>,
    commands: mpsc::UnboundedSender<Command>,
    waker: Waker,
    archive: Archive,
    client: Option<Arc<Client>>,
    handle: Option<BotHandle>,
    wa_sender: mpsc::UnboundedSender<RuntimeEvent>,
    me_pn: Option<String>,
    me_lid: Option<String>,
    me_name: Option<String>,
    me_about: Option<String>,
    /// Privacy-id user part to phone-number user part.
    lid_to_pn: HashMap<String, String>,
    contacts: HashMap<String, Contact>,
    status: LinkStatus,
    pairing_phone: Option<String>,
    pair_code: Option<String>,
    qr: Option<String>,
    syncing: bool,
    sync_deadline: Option<Instant>,
    /// Groups queued or already requested. Queries are rate-limited.
    group_info_requested: HashSet<String>,
    /// Pending group metadata queue.
    group_info_queue: std::collections::VecDeque<String>,
    /// Group metadata attempt counts.
    /// Bumped whenever a leave is confirmed. `query_group_info` runs in a
    /// spawned task, so metadata asked for before the leave can land after it;
    /// the snapshot carries the generation it was issued in and a stale one
    /// cannot resurrect the chat.
    leave_generation: HashMap<String, u64>,
    /// Bumped whenever a rename made here is confirmed, for the same reason:
    /// metadata asked for before it must not bring the old subject back.
    subject_generation: HashMap<String, u64>,
    /// Bumped whenever a permission or member change made here is accepted:
    /// metadata asked for before it (the library joins a query already in
    /// flight) must not bring the old permissions or members back.
    settings_generation: HashMap<String, u64>,
    /// The photo each group was last sent, kept until WhatsApp answers so an
    /// accepted one shows at once rather than after a lookup the server may
    /// still answer with the old picture.
    group_pictures_sent: HashMap<ChatId, Vec<u8>>,
    /// Message acks seen before their `TimerSet`, by message id and bounded in
    /// time and count.
    early_acks: HashMap<String, disappearing::EarlyAck>,
    /// Bumped when the account unlinks, so a late completion (a timer's or a
    /// group edit's) or ack from the old session is ignored rather than
    /// written to the next one.
    account_session: u64,
    /// Bumped on every `refresh_communities` call so older snapshots cannot
    /// overwrite a newer refresh within the same account session.
    communities_refresh_generation: u64,
    /// Description notices must outlive metadata requested before they arrived.
    description_generation: HashMap<String, u64>,
    /// Superseded metadata operations cannot update the archive or retry queue.
    group_info_generation: HashMap<String, u64>,
    /// The newest edit sent from here and the newest one applied, per
    /// message. The archive changes only when WhatsApp accepts an edit.
    edits: HashMap<(ChatId, String), EditGenerations>,
    edit_sequence: u64,
    group_info_tries: HashMap<String, u32>,
    /// Next retry time for failed group metadata requests.
    group_info_retry: Vec<(Instant, String)>,
    /// Direct chats whose contact's presence was asked for.
    presence_subscribed: HashSet<String>,
    /// Direct chats whose contact's presence is asked for once connected.
    presence_waiting: HashSet<String>,
    /// Chosen folder for new downloads, when not the cache.
    download_folder: Option<PathBuf>,
    /// Clean each chosen root once, before this worker can start downloads there.
    cleaned_download_folders: HashSet<PathBuf>,
    /// Settings' "Keep chats archived", for an account whose phone has not
    /// sent its own. Off, a new message unarchives its chat here, as the
    /// phone does; WhatsApp sends no mutation for it.
    keep_chats_archived: bool,
    /// The phone's own "Keep chats archived", inverted as WhatsApp sends it
    /// (`Some(true)`: a new message unarchives). It wins over Settings'.
    phone_unarchive_chats: Option<bool>,
    /// The phone's own "Disable link previews": while on, nothing is fetched
    /// for a link we send. Also on until the phone has said.
    link_previews_disabled: bool,
    /// The phone has not said yet, so its setting is read from a snapshot.
    link_previews_unknown: bool,
    /// That read is running.
    link_previews_reading: bool,
    /// The composer's page fetch in flight; a newer request aborts it.
    preview_fetch: Option<tokio::task::JoinHandle<()>>,
    /// The stored phone setting could not be read at startup; it is read
    /// again when needed, and chats stay archived until it is.
    phone_unarchive_unread: bool,
    /// Whether the window is focused and visible.
    online_wanted: bool,
    /// When `online_wanted` last changed.
    online_changed: Instant,
    /// The presence last confirmed on this connection.
    online_sent: Option<bool>,
    /// A presence request currently awaiting its result.
    presence_in_flight: bool,
    /// Push-name sync can trigger a library-owned availability announcement.
    presence_refresh_pending: bool,
    /// Invalidates completions from an older connection.
    presence_generation: u64,
    /// Bumped by each connection's followed-channel query, so the answer of
    /// an earlier one cannot rename or drop channels after a newer one.
    channel_list_generation: u64,
    /// Pending phone-history requests by chat.
    pending_older: HashMap<ChatId, OlderRequest>,
    /// Chats already told that the phone did not answer; cleared when the
    /// phone sends that chat's history or the link reconnects.
    older_warned: HashSet<ChatId>,
    /// Whether the window shows the phone-silence warning. Any page from the
    /// phone takes it back, so it outlives `older_warned`'s resets.
    phone_silence_shown: bool,
    /// Deferred profile-picture requests and how to retry them.
    pending_avatars: HashMap<(String, bool), PendingAvatar>,
    /// Followed channels' pictures, which no profile-picture lookup finds.
    channel_pictures: channel_pictures::ChannelPictures,
    /// Active recent-sticker downloads by hash.
    sticker_fetches: HashSet<String>,
    /// Active chat-sticker downloads by chat and message id.
    sticker_downloads: HashSet<(ChatId, String)>,
    /// Cancel flags of the files being sent.
    /// Content hashes of the stickers last listed in Recent, by file.
    recent_hashes: HashMap<PathBuf, String>,
    /// Sticker emojis by file, with the size and time they were read at.
    emoji_cache: HashMap<PathBuf, EmojiStamp>,
    /// Favorite stickers being fetched from the phone's list, by hash.
    favorite_fetches: HashSet<String>,
    /// Favorites waiting for their turn, and the pause the server asked for.
    sticker_pace: sticker_pace::Pace,
    /// Recent stickers whose download failed this session, not asked again.
    sticker_failed: HashSet<String>,
    /// Chat stickers whose picker download failed this session, not asked
    /// again.
    sticker_download_failed: HashSet<(ChatId, String)>,
    /// The server paused picker downloads with some left to fetch; the tick
    /// fetches them once the pause is over.
    sticker_resume: bool,
    /// Chat stickers clicked while a picker download of theirs was in
    /// flight, downloaded again, re-upload and all, if that one fails.
    sticker_clicked: HashSet<(ChatId, String)>,
    /// Those clicked stickers downloading again; one that arrives refreshes
    /// the picker's shelves, as a picker download would.
    sticker_retried: HashSet<(ChatId, String)>,
    /// Picker stickers that arrived since the shelves were last sent.
    sticker_arrivals: usize,
    /// Whether favorite changes are on their way to the phone.
    favorites_pushing: bool,
    /// More favorite changes arrived while a push was running.
    favorites_again: bool,
    /// The phone's favorites from before CosmicZap followed them were replayed.
    favorites_recovered: bool,
    /// That replay is running.
    favorites_recovering: bool,
    /// The phone's contacts from before first names were kept were replayed.
    first_names_recovered: bool,
    /// That replay is running.
    first_names_recovering: bool,
    /// Bot chats whose profile name was asked this session.
    bot_names_asked: HashSet<String>,
    /// The phone's stars from before CosmicZap followed them were replayed.
    stars_recovered: bool,
    /// That replay is running.
    stars_recovering: bool,
    /// True once `regular_high` has been replayed for WASA root secrets.
    wasa_roots_recovered: bool,
    /// True while that WASA root snapshot replay is running.
    wasa_roots_recovering: bool,
    /// True once an undecryptable bot reply triggered a fallback snapshot
    /// replay on this connection.
    wasa_bot_failure_resynced: bool,
    /// True when an undecryptable bot reply arrived while connecting or while
    /// another WASA replay was already in flight.
    wasa_bot_failure_pending: bool,
    /// Failure-notice placeholder row id for a readable bot reply that later
    /// received undecryptable edit chunks, keyed by `(chat, target_id)`.
    bot_edit_placeholders: HashMap<(ChatId, String), String>,
    /// Active attachment downloads by chat, message id, and carousel card.
    downloads: HashSet<(ChatId, String, Option<usize>)>,
    /// Status pictures downloading now, by status id.
    status_downloads: HashSet<String>,
    /// Serial forward in flight. The next send waits for the running one.
    forward_queue: Option<ForwardQueue<ForwardJob>>,
    call: Option<calls::CallRuntime>,
    /// Group calls ringing on the phone that this device does not join while group calls are off
    /// (`calls::GROUP_CALLS_ENABLED`): kept only so each is filed in its group as it ends, as a
    /// call that rang here and was answered elsewhere or missed is. Oldest first, a few at most.
    phone_only_calls: Vec<crate::calls::Call>,
    /// The devices the call screen was last handed, kept so a device that goes away can be named
    /// by the description the user saw in the picker rather than by its node name.
    call_devices: crate::calls::DeviceList,
    /// The microphone, speaker and camera picked in Settings, which every call starts on.
    preferred_devices: crate::settings::DevicePreferences,
}

/// How many of a chat's newest messages are searched for one the phone has.
const PHONE_RANGE_LOOKBACK: usize = 20;

/// The range WhatsApp checks before it archives or unarchives a chat on the
/// phone: the chat's newest message. A phone left the chat in place when
/// the change came without one. A row CosmicZap invented (a local call entry,
/// a disappearing-timer notice) was never sent under that id, so it gives its
/// time but names no message, and a message without a time is treated as
/// none.
fn archive_range(jid: &Jid, last: Option<&Message>) -> whatsapp_rust::SyncActionMessageRange {
    let Some(last) = last.filter(|last| last.timestamp > 0) else {
        return whatsapp_rust::message_range(crate::util::now(), None, Vec::new());
    };
    let participant = (jid.is_group() && !last.from_me)
        .then(|| Worker::jid_of(&last.sender))
        .flatten();
    let key = (!crate::model::local_message_id(&last.id))
        .then(|| whatsapp_rust::MessageId::new(&last.id).ok())
        .flatten()
        .and_then(|id| {
            whatsapp_rust::MessageRef::new(jid, id, participant.as_ref(), last.from_me).ok()
        });
    whatsapp_rust::message_range(last.timestamp, None, key.map(|key| (key, last.timestamp)))
}

impl Worker {
    fn emit(&self, mut event: Event) {
        if let Event::Syncing(syncing) = &mut event {
            *syncing |= !self.privacy_ready;
        }
        // An upgraded archive has no reliable lock state until the library's
        // authenticated replay has completed. Keep private content off the UI
        // and out of notifications during recovery, including failed retries.
        // A call is withheld too: its chat may be locked, and until the lock collection is loaded
        // the interface cannot know it, so an incoming call would take the window and name a
        // hidden caller. It is re-sent from `reveal_private_content` once the locks are known, so
        // a call that arrived mid-recovery still rings rather than being lost.
        if !self.privacy_ready
            && matches!(
                event,
                Event::Blocklist { .. }
                    | Event::BlocklistMapped { .. }
                    | Event::Chats(_)
                    | Event::Drafts(_)
                    | Event::ChatHits { .. }
                    | Event::ChatUpdated(_)
                    | Event::Messages { .. }
                    | Event::MessageUpdated(_)
                    | Event::Incoming { .. }
                    | Event::ReadElsewhere { .. }
                    | Event::Contacts(_)
                    | Event::SearchHits { .. }
                    | Event::Labels(_)
                    | Event::Communities(_)
                    | Event::Typing { .. }
                    | Event::Call(_)
                    | Event::PhoneOnlyCall(_)
                    | Event::CallLog { .. }
                    | Event::CallDevices(_)
                    | Event::StarredList(_)
                    | Event::Pins { .. }
                    | Event::ChatShared { .. }
                    | Event::ChatSharedChanged(_)
                    | Event::ChatMedia { .. }
                    | Event::Statuses(_)
            )
        {
            return;
        }
        let _ = self.events.send(event);
        self.waker.wake();
    }

    /// Syncs a chat setting to the phone without blocking the worker.
    fn tell_phone<F, Fut>(&self, chat: &str, call: F)
    where
        F: FnOnce(Arc<Client>, Jid) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let (Some(client), Some(jid)) = (self.client.clone(), Self::jid_of(chat)) else {
            return;
        };
        tokio::spawn(async move {
            if call(client, jid).await.is_err() {
                log::warn!("could not synchronize a chat preference");
            }
        });
    }

    /// The chat's newest message the phone has: a send still pending or
    /// failed here may never have reached it, and a disappearing-timer notice
    /// was filed under an id the phone never issued. Either is no boundary
    /// there, though the notice keeps its place in the transcript.
    fn newest_on_phone(&self, chat: &str) -> Result<Option<Message>, rusqlite::Error> {
        Ok(self
            .archive
            .messages(chat, None, PHONE_RANGE_LOOKBACK)?
            .into_iter()
            .rev()
            .find(Message::known_to_phone))
    }

    fn load_state(&mut self) {
        self.me_pn = self.archive.meta("me_pn").ok().flatten();
        self.me_lid = self.archive.meta("me_lid").ok().flatten();
        self.me_name = self.archive.meta("me_name").ok().flatten();
        // An empty value records that the account has no About text.
        self.me_about = self
            .archive
            .meta("me_about")
            .ok()
            .flatten()
            .filter(|about| !about.is_empty());
        if let Ok(lids) = self.archive.lids() {
            self.lid_to_pn = lids.into_iter().collect();
        }
        if let Ok(contacts) = self.archive.contacts() {
            self.contacts = contacts
                .into_iter()
                .map(|contact| (contact.id.clone(), contact))
                .collect();
        }
        self.retry_confirmed_message_removals();
        if self.me_pn.is_some() || self.me_lid.is_some() {
            self.emit(self.me_event());
        }
        self.emit(Event::LinkPreviewsDisabled(self.link_previews_disabled));
        self.emit(Event::Contacts(self.contacts.values().cloned().collect()));
        self.emit_chats();
    }
}

/// Fallback chat name from a phone number or bare id.
fn fallback_name(id: &str) -> String {
    match crate::model::phone_of(id) {
        Some(digits) => crate::util::phone(digits),
        None if ChatKind::from_id(id) == ChatKind::Group => String::new(),
        None => id.split('@').next().unwrap_or(id).to_owned(),
    }
}

/// Whether a chat's stored name outranks one rebuilt from contacts: a group's
/// subject, or a channel's name from the server. A channel still showing its
/// bare id may be renamed.
fn keeps_its_name(chat: &Chat) -> bool {
    chat.kind == ChatKind::Group
        || (chat.is_channel() && chat.name != fallback_name(&chat.id))
        // A bot's name from its profile (`bot_names`).
        || (crate::model::is_bot(&chat.id) && !bot_names::needs_bot_name(chat))
}

fn seconds(timestamp: i64) -> i64 {
    if timestamp > 100_000_000_000 {
        timestamp / 1000
    } else {
        timestamp.max(0)
    }
}

impl BaseMessage for wa::Message {
    fn base_message(&self) -> &wa::Message {
        let mut current = self;
        macro_rules! peel {
            ($field:ident) => {
                if let Some(inner) = current
                    .$field
                    .as_option()
                    .and_then(|wrapper| wrapper.message.as_option())
                {
                    current = inner;
                }
            };
        }
        peel!(device_sent_message);
        peel!(ephemeral_message);
        peel!(view_once_message);
        peel!(view_once_message_v2);
        peel!(view_once_message_v2_extension);
        peel!(document_with_caption_message);
        peel!(edited_message);
        current
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod receipt_tests;

#[cfg(test)]
mod chat_removal_tests;

#[cfg(test)]
mod missing_attachment_tests;

#[cfg(test)]
mod send_order_tests;

#[cfg(test)]
mod saved_download_tests;

#[cfg(test)]
mod older_history_tests;

#[cfg(test)]
mod gif_pagination_tests;

#[cfg(test)]
mod lottie_sticker_tests;

#[cfg(test)]
mod extended_poll_tests;
