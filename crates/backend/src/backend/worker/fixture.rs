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
        privacy_ready: true,
        privacy_confirmed: true,
        privacy_snapshot: false,
        privacy_reveal_at: None,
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
        me_pn: Some("15550001111@s.whatsapp.net".to_owned()),
        me_lid: None,
        me_name: None,
        me_about: None,
        lid_to_pn: HashMap::new(),
        contacts: HashMap::new(),
        status: LinkStatus::Connected,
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
        phone_unarchive_chats: None,
        phone_unarchive_unread: false,
        link_previews_disabled: false,
        link_previews_unknown: false,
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
        favorites_recovered: true,
        favorites_recovering: false,
        first_names_recovered: true,
        first_names_recovering: false,
        bot_names_asked: HashSet::new(),
        stars_recovered: true,
        stars_recovering: false,
        wasa_roots_recovered: true,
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
