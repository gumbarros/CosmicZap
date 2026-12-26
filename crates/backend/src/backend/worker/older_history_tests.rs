use super::*;

const CHAT: &str = "4915700000002@s.whatsapp.net";

/// A phone-history request that has waited past the patience.
fn waiting(worker: &mut Worker, explicit: bool) {
    asked(worker, explicit, false, 0, None);
    worker
        .older
        .pending
        .get_mut(CHAT)
        .expect("the request")
        .asked = Instant::now()
        .checked_sub(PHONE_PATIENCE * 2)
        .expect("the clock runs past the patience");
}

/// A phone-history request still within the patience, with the serial
/// and the id it went out under.
fn asked(
    worker: &mut Worker,
    explicit: bool,
    background: bool,
    serial: u64,
    request: Option<&str>,
) {
    worker.older.pending.insert(
        CHAT.to_owned(),
        OlderRequest {
            asked: Instant::now(),
            before: (100, "m100".into()),
            explicit,
            background,
            serial,
            request: request.map(str::to_owned),
        },
    );
}

/// The silent flags of the `OlderFetched` events, in order.
fn silences(events: &[Event]) -> Vec<bool> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::OlderFetched { chat, silent, .. } if chat == CHAT => Some(*silent),
            _ => None,
        })
        .collect()
}

fn pages(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, Event::Messages { older: true, .. }))
        .count()
}

/// The prefetch is waiting on this chat, as `pump_prefetch` leaves it.
fn prefetching(worker: &mut Worker) {
    worker.prefetch.configure(true, None);
    worker.prefetch.start_history(CHAT.to_owned());
}

/// A background page fills the archive and nothing else: no page for the
/// view, no answer counted against the phone, and the prefetch's turn
/// ends.
#[test]
fn a_background_page_stays_quiet() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    prefetching(&mut worker);
    asked(&mut worker, false, true, 1, Some("bg"));
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, Some("bg"));
    let events = drain(&events);
    assert_eq!(silences(&events), [true]);
    assert_eq!(pages(&events), 0, "the view does not move");
    assert!(worker.older.pending.is_empty());
    assert!(
        worker
            .prefetch
            .next_history(Instant::now(), false)
            .is_none(),
        "the turn ended and the gap before the next one began"
    );
}

/// The worker distinguishes a silent response from a send error: the next
/// chat is ready at the ordinary gap, not an account-wide retry delay.
#[test]
fn a_background_timeout_does_not_back_off_other_chats() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    prefetching(&mut worker);
    worker.prefetch.set_chats(&[
        Chat::new(CHAT.into(), "First".into()),
        Chat::new("other@s.whatsapp.net".into(), "Other".into()),
    ]);
    asked(&mut worker, false, true, 1, Some("bg"));
    worker.older.pending.get_mut(CHAT).unwrap().asked =
        Instant::now().checked_sub(PHONE_PATIENCE * 2).unwrap();
    worker.expire_older_requests();
    assert_eq!(silences(&drain(&events)), [true]);
    assert_eq!(
        worker
            .prefetch
            .next_history(Instant::now() + prefetch::HISTORY_GAP, false)
            .as_deref(),
        Some("other@s.whatsapp.net")
    );
}

/// A reader who scrolls up while a background request for the chat is
/// out takes it over: its answer is their page.
#[test]
fn the_reader_takes_over_a_background_request() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    prefetching(&mut worker);
    asked(&mut worker, false, true, 1, Some("bg"));
    assert!(!worker.fetch_older(CHAT.to_owned(), true, false));
    let request = &worker.older.pending[CHAT];
    assert!(!request.background && request.explicit);
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, Some("bg"));
    let events = drain(&events);
    assert_eq!(silences(&events), [false]);
    assert_eq!(pages(&events), 1, "the reader's page shows");
}

/// The bug the ids fix: a background request times out, the reader asks
/// for the same chat, and the background's late answer arrives first. It
/// names the background request, so it stays quiet and the reader keeps
/// waiting for their own answer, which then shows.
#[test]
fn a_late_background_answer_does_not_take_the_readers_request() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    prefetching(&mut worker);
    asked(&mut worker, false, true, 1, Some("bg"));
    worker.older.pending.get_mut(CHAT).unwrap().asked =
        Instant::now().checked_sub(PHONE_PATIENCE * 2).unwrap();
    worker.expire_older_requests();
    let timeout = drain(&events);
    assert_eq!(silences(&timeout), [true], "a quiet timeout");
    assert_eq!(warnings(&timeout), 0);

    asked(&mut worker, true, false, 2, Some("reader"));
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, Some("bg"));
    let early = drain(&events);
    assert_eq!(silences(&early), [true]);
    assert_eq!(pages(&early), 0);
    assert_eq!(
        worker.older.pending[CHAT].serial, 2,
        "the reader's request still waits"
    );

    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[40]), false);
    worker.answer_older(filed, Some("reader"));
    let events = drain(&events);
    assert_eq!(silences(&events), [false]);
    assert_eq!(pages(&events), 1);
    assert!(worker.older.pending.is_empty());
}

/// A matched late page breaks the timeout streak without completing or
/// changing the newer background request for the same chat.
#[test]
fn a_late_background_page_resets_the_timeout_streak() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    prefetching(&mut worker);
    worker
        .prefetch
        .set_chats(&[Chat::new(CHAT.into(), "First".into())]);
    asked(&mut worker, false, true, 1, Some("old"));
    worker.older.pending.get_mut(CHAT).unwrap().asked =
        Instant::now().checked_sub(PHONE_PATIENCE * 2).unwrap();
    worker.expire_older_requests();
    drain(&events);

    worker.prefetch.start_history(CHAT.into());
    asked(&mut worker, false, true, 2, Some("new"));
    let asked_at = worker.older.pending[CHAT].asked;
    let before = worker.older.pending[CHAT].before.clone();
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, Some("old"));
    let late = drain(&events);
    assert_eq!(silences(&late), [true]);
    assert_eq!(pages(&late), 0);
    let pending = &worker.older.pending[CHAT];
    assert_eq!(pending.serial, 2);
    assert_eq!(pending.request.as_deref(), Some("new"));
    assert_eq!(pending.asked, asked_at);
    assert_eq!(pending.before, before);
    assert!(pending.background);
    assert!(
        worker
            .prefetch
            .next_history(Instant::now() + Duration::from_secs(900), false)
            .is_none()
    );

    for serial in 2..=3 {
        if serial == 3 {
            worker.prefetch.start_history(CHAT.into());
            asked(&mut worker, false, true, serial, Some("third"));
        }
        worker.older.pending.get_mut(CHAT).unwrap().asked =
            Instant::now().checked_sub(PHONE_PATIENCE * 2).unwrap();
        worker.expire_older_requests();
        drain(&events);
    }
    assert_eq!(
        worker
            .prefetch
            .next_history(Instant::now() + Duration::from_secs(900), false)
            .as_deref(),
        Some(CHAT),
        "only the two timeouts since the late page count"
    );
}

/// Without ids, answers are matched by chat. The late background answer
/// then pages the reader's view (it holds what they asked for), and the
/// reader's own answer afterwards is matched to the request that timed
/// out, so nothing is reported for it.
#[test]
fn without_ids_answers_are_matched_by_chat() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    prefetching(&mut worker);
    asked(&mut worker, false, true, 1, None);
    worker.older.pending.get_mut(CHAT).unwrap().asked =
        Instant::now().checked_sub(PHONE_PATIENCE * 2).unwrap();
    worker.expire_older_requests();
    drain(&events);
    asked(&mut worker, true, false, 2, None);

    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, None);
    let events_now = drain(&events);
    assert_eq!(silences(&events_now), [false]);
    assert_eq!(pages(&events_now), 1);

    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[40]), false);
    worker.answer_older(filed, None);
    assert_eq!(silences(&drain(&events)), [true]);
    assert!(worker.older.late.is_empty());
}

/// Once answers are known to carry the request's id, an answer with an
/// id that is none of ours (a poll's history request) is nobody's page:
/// the reader's request keeps waiting for its own.
#[test]
fn an_answer_to_someone_elses_request_leaves_the_reader_waiting() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.older.ids_match = true;
    asked(&mut worker, true, false, 1, Some("reader"));
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, Some("poll"));
    let events = drain(&events);
    assert_eq!(silences(&events), [true]);
    assert_eq!(pages(&events), 0);
    assert!(worker.older.pending.contains_key(CHAT));
}

/// A request whose send has not returned has no id yet. Its answer can
/// still overtake the send result, and is then still its answer.
#[test]
fn an_answer_that_overtakes_its_send_result_is_still_matched() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.older.ids_match = true;
    asked(&mut worker, true, false, 1, None);
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, Some("reader"));
    assert_eq!(silences(&drain(&events)), [false]);
    assert!(worker.older.pending.is_empty());
}

/// The send result names the request by its serial, so it lands on the
/// request it belongs to, waiting or timed out.
#[tokio::test]
async fn the_send_result_records_the_requests_id() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    asked(&mut worker, false, true, 1, None);
    worker.older.pending.get_mut(CHAT).unwrap().asked =
        Instant::now().checked_sub(PHONE_PATIENCE * 2).unwrap();
    worker.expire_older_requests();
    asked(&mut worker, true, false, 2, None);
    for (serial, id) in [(1, "bg"), (2, "reader")] {
        worker
            .handle_command(Command::OlderSent {
                chat: CHAT.to_owned(),
                serial,
                request: id.to_owned(),
            })
            .await;
    }
    assert_eq!(worker.older.late[0].request.as_deref(), Some("bg"));
    assert_eq!(
        worker.older.pending[CHAT].request.as_deref(),
        Some("reader")
    );
}

/// A send failure belongs to the request it came from. One that comes
/// after a newer request for the chat leaves that request alone.
#[tokio::test]
async fn a_late_send_failure_leaves_the_newer_request() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    asked(&mut worker, false, true, 1, None);
    worker.older.pending.get_mut(CHAT).unwrap().asked =
        Instant::now().checked_sub(PHONE_PATIENCE * 2).unwrap();
    worker.expire_older_requests();
    drain(&events);
    asked(&mut worker, true, false, 2, None);
    worker
        .handle_command(Command::OlderFailed {
            chat: CHAT.to_owned(),
            serial: 1,
            error: "fixture failure".into(),
        })
        .await;
    let events = drain(&events);
    assert!(silences(&events).is_empty(), "{events:?}");
    assert_eq!(warnings(&events), 0);
    assert_eq!(worker.older.pending[CHAT].serial, 2);
    assert!(worker.older.late.is_empty());
}

/// A background request that fails is its own failure: nothing is shown
/// for a request nobody made.
#[tokio::test]
async fn a_background_failure_stays_quiet() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    prefetching(&mut worker);
    asked(&mut worker, false, true, 1, None);
    worker
        .handle_command(Command::OlderFailed {
            chat: CHAT.to_owned(),
            serial: 1,
            error: "fixture failure".into(),
        })
        .await;
    let events = drain(&events);
    assert_eq!(silences(&events), [true]);
    assert_eq!(warnings(&events), 0);
    assert!(worker.older.pending.is_empty());
}

/// Timed-out requests are remembered for their late answers, but only so
/// many.
#[test]
fn late_requests_are_bounded() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    for serial in 0..(LATE_OLDER_LIMIT as u64 + 5) {
        waiting(&mut worker, false);
        worker.older.pending.get_mut(CHAT).unwrap().serial = serial;
        worker.expire_older_requests();
    }
    assert_eq!(worker.older.late.len(), LATE_OLDER_LIMIT);
    assert_eq!(worker.older.late[0].serial, 5, "the oldest go first");
}

fn drain(events: &std::sync::mpsc::Receiver<Event>) -> Vec<Event> {
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

fn warnings(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, Event::Error(_) | Event::PhoneSilent(_)))
        .count()
}

fn fetched(events: &[Event]) -> Option<bool> {
    events.iter().find_map(|event| match event {
        Event::OlderFetched { chat, more, .. } if chat == CHAT => Some(*more),
        _ => None,
    })
}

/// Opening a short or empty chat asks the phone on its own; a phone with
/// nothing to add leaves that unanswered, which is no news (#325).
#[test]
fn an_unanswered_automatic_request_stays_silent() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    waiting(&mut worker, false);
    worker.expire_older_requests();
    let events = drain(&events);
    assert_eq!(warnings(&events), 0);
    assert_eq!(
        fetched(&events),
        Some(true),
        "the app backs off and may retry"
    );
    assert!(worker.older.pending.is_empty());
}

#[test]
fn a_reader_request_warns_once_until_the_phone_answers() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);

    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 0, "once per chat");

    // The phone sends this chat's history: a later silence is news again.
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, None);
    drain(&events);
    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);
}

/// The reader opens WhatsApp on the phone after the warning, and its
/// late answer arrives: the warning no longer holds and is taken back.
#[test]
fn a_late_answer_takes_back_the_warning() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);

    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, None);
    let events_now = drain(&events);
    assert_eq!(silences(&events_now), [false], "the reader's page shows");
    assert!(
        events_now
            .iter()
            .any(|event| matches!(event, Event::PhoneAnswered)),
        "{events_now:?}"
    );

    // An answer with no warning out takes nothing back.
    asked(&mut worker, true, false, 1, None);
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[40]), false);
    worker.answer_older(filed, None);
    assert!(
        !drain(&events)
            .iter()
            .any(|event| matches!(event, Event::PhoneAnswered))
    );
}

/// A reconnect forgets which chats were warned, so that a later silence
/// is news. The warning stays on screen all the same, and the phone's
/// next page still takes it back.
#[test]
fn a_warning_from_before_a_reconnect_is_still_taken_back() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);

    worker.older.warned.clear();
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50]), false);
    worker.answer_older(filed, None);
    assert!(resolved(&drain(&events)));
}

/// A phone that answers it holds nothing older is online all the same.
#[test]
fn an_empty_answer_takes_back_the_warning() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);

    worker.answer_older(vec![(CHAT.to_owned(), 0, Some(false))], None);
    assert!(resolved(&drain(&events)));
}

/// Another chat's answer takes the warning back. A new silence in the
/// chat that warned is news again, since nothing on screen says it.
#[test]
fn a_chat_warns_again_after_another_chats_answer() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);

    worker.answer_older(vec![("other@s.whatsapp.net".to_owned(), 1, None)], None);
    assert!(resolved(&drain(&events)));

    waiting(&mut worker, true);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);
}

/// Unlinking or removing the account leaves no phone to be silent.
#[tokio::test]
async fn leaving_the_account_takes_back_the_warning() {
    for remove in [false, true] {
        let (mut worker, events, _, _) = receipt_tests::worker();
        waiting(&mut worker, true);
        worker.expire_older_requests();
        assert_eq!(warnings(&drain(&events)), 1);

        if remove {
            worker.handle_command(Command::RemoveAccount).await;
        } else {
            worker.on_logged_out().await;
        }
        let events = drain(&events);
        assert!(resolved(&events), "remove: {remove}");
        if remove {
            // The app applies it while the account is still listed.
            let resolution = events
                .iter()
                .position(|event| matches!(event, Event::PhoneAnswered));
            let removal = events
                .iter()
                .position(|event| matches!(event, Event::AccountRemoved));
            assert!(resolution < removal, "{events:?}");
        }
    }
}

fn resolved(events: &[Event]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, Event::PhoneAnswered))
}

#[test]
fn scrolling_up_during_an_automatic_request_makes_it_the_readers() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    waiting(&mut worker, false);
    worker.fetch_older(CHAT.to_owned(), true, false);
    assert!(worker.older.pending[CHAT].explicit);
    worker.expire_older_requests();
    assert_eq!(warnings(&drain(&events)), 1);
}

#[tokio::test]
async fn a_failed_automatic_request_stays_silent() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    for (explicit, expected) in [(false, 0), (true, 1)] {
        waiting(&mut worker, explicit);
        worker
            .handle_command(Command::OlderFailed {
                chat: CHAT.to_owned(),
                serial: 0,
                error: "fixture failure".into(),
            })
            .await;
        let events = drain(&events);
        assert_eq!(warnings(&events), expected, "explicit: {explicit}");
        assert_eq!(fetched(&events), Some(true));
    }
}

/// A chat the phone said it holds nothing older for is never asked again,
/// even in a later session.
#[test]
fn a_chat_at_its_start_is_not_asked_again() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    let mut history = chat_removal_tests::history(CHAT, &[100]);
    history.chats[0].more_on_phone = Some(false);
    worker.apply_history(history, true);
    assert!(worker.archive.history_start(CHAT).unwrap());
    drain(&events);

    worker.fetch_older(CHAT.to_owned(), true, false);
    assert_eq!(
        fetched(&drain(&events)),
        Some(false),
        "the app stops asking"
    );
    assert!(worker.older.pending.is_empty());
}

#[test]
fn history_fidelity_reload_returns_overlapping_rows_before_its_anchor() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker.apply_history(chat_removal_tests::history(CHAT, &[50, 100]), false);
    worker.archive.set_history_start(CHAT).unwrap();
    drain(&events);
    // The reader chose m100, not the archive's oldest message m50.
    waiting(&mut worker, true);
    let filed = worker.apply_history(chat_removal_tests::history(CHAT, &[50, 75]), false);
    worker.answer_older(filed, None);
    let messages = drain(&events)
        .into_iter()
        .find_map(|event| match event {
            Event::Messages {
                messages,
                older: true,
                ..
            } => Some(messages),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["m50", "m75"]
    );
    assert!(worker.older.pending.is_empty());

    // A known start prevents fetching older history, but not repairing it.
    worker.reload_history(CHAT.into(), "m100".into());
    assert_eq!(
        fetched(&drain(&events)),
        Some(true),
        "offline, rather than refused at the chat start"
    );
}

#[test]
fn more_on_the_phone_keeps_the_chat_open_to_asking() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    let mut history = chat_removal_tests::history(CHAT, &[100]);
    history.chats[0].more_on_phone = Some(true);
    worker.apply_history(history, true);
    worker.apply_history(chat_removal_tests::history(CHAT, &[90]), true);
    assert!(!worker.archive.history_start(CHAT).unwrap());
}
