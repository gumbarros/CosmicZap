//! A worker with an archive in memory and no connection, for tests here and,
//! through `backend::test_support`, in the crates above.
use super::*;

pub(super) fn worker() -> (
    Worker,
    std::sync::mpsc::Receiver<Event>,
    mpsc::UnboundedReceiver<Command>,
    mpsc::UnboundedReceiver<RuntimeEvent>,
) {
    let (events, events_rx) = std::sync::mpsc::channel();
    let (commands, inbox) = mpsc::unbounded_channel();
    let (wa_sender, wa_events) = mpsc::unbounded_channel();
    // Each worker gets its own directory: tests run in parallel, and one
    // test's cached avatar or download must not answer another's lookup.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root =
        std::env::temp_dir().join(format!("cosmiczap-worker-test-{}-{n}", std::process::id()));
    let worker = Worker {
        cache_drops_after_commit: Default::default(),
        locale: crate::i18n::Locale::default(),
        privacy: PrivacyGate {
            ready: true,
            confirmed: true,
            snapshot: false,
            reveal_at: None,
            attempts: 0,
            warned: false,
            recovering: false,
            generation: 0,
            retry: Instant::now(),
        },
        blocklist: Default::default(),
        message_removals_in_flight: HashSet::new(),
        contact_generation: 0,
        stars: StarSync {
            generation: HashMap::new(),
            session: 0,
            recovered: true,
            recovering: false,
        },
        archive_requests: HashMap::new(),
        archive_sequence: 0,
        account_session: 0,
        communities_refresh_generation: 0,
        early_acks: HashMap::new(),
        pin_generation: HashMap::new(),
        reactions_sending: HashMap::new(),
        withheld_pages: Vec::new(),
        dirs: crate::paths::AppDirs::under(&root).as_account(),
        events,
        commands,
        waker: Waker::default(),
        archive: Archive::in_memory().expect("archive"),
        client: None,
        handle: None,
        call: None,
        phone_only_calls: Vec::new(),
        call_devices: crate::calls::DeviceList::default(),
        preferred_devices: crate::settings::DevicePreferences::default(),
        wa_sender,
        own: OwnIdentity {
            pn: Some("15550001111@s.whatsapp.net".to_owned()),
            lid: None,
            name: None,
            about: None,
        },
        lid_to_pn: HashMap::new(),
        contacts: HashMap::new(),
        status: LinkStatus::Connected,
        pairing: Default::default(),
        syncing: false,
        sync_deadline: None,
        group_info: Default::default(),
        group_pictures_sent: HashMap::new(),
        edits: Default::default(),
        presence: PresenceState {
            wanted: false,
            changed: Instant::now(),
            sent: None,
            in_flight: false,
            refresh_pending: false,
            generation: 0,
            subscribed: HashSet::new(),
            waiting: HashSet::new(),
        },
        download_folder: None,
        cleaned_download_folders: HashSet::new(),
        unarchive: UnarchiveRule {
            keep_archived: true,
            phone: None,
            phone_unread: false,
        },
        link_previews: LinkPreviews {
            disabled: false,
            unknown: false,
            reading: false,
            fetch: None,
        },
        channel_list_generation: 0,
        older: Default::default(),
        pending_avatars: HashMap::new(),
        channel_pictures: Default::default(),
        picker: Default::default(),
        favorites: FavoriteStickers {
            fetches: HashSet::new(),
            pushing: false,
            again: false,
            recovered: true,
            recovering: false,
        },
        first_names: FirstNames {
            recovered: true,
            recovering: false,
        },
        bot_names_asked: HashSet::new(),
        wasa: WasaRecovery {
            roots_recovered: true,
            roots_recovering: false,
            bot_failure_resynced: false,
            bot_failure_pending: false,
        },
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
        interactive_sending: HashMap::new(),
        awaiting_ack: HashMap::new(),
        send_turns: HashMap::new(),
        sticker_sends: Default::default(),
        receipts_watch: None,
        receipts_pruned: Instant::now(),
        early: Default::default(),
        link_watch: Default::default(),
        forward_queue: None,
    };
    worker
        .archive
        .set_meta("me_pn", "15550001111@s.whatsapp.net")
        .unwrap();
    (worker, events_rx, inbox, wa_events)
}

/// What a worker reports as it learns the phone number behind the privacy id
/// of a locked chat, `lid`: the block list before, then every event in order.
pub fn locked_contact_mapped(lid: &str, blocked: bool) -> (crate::blocking::Blocklist, Vec<Event>) {
    let (mut worker, events, _, _) = worker();
    worker.archive.ensure_chat(lid, "Private fixture").unwrap();
    worker.archive.set_locked(lid, true).unwrap();
    worker.blocklist.ids = Some(if blocked {
        [lid.into()].into()
    } else {
        HashSet::new()
    });
    let before = worker.blocklist.clone();
    worker.learn_lid(lid.trim_end_matches("@lid"), "15550002222");
    (before, events.try_iter().collect())
}
