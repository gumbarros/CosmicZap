//! Forward batches and the forwarding limit.

use super::*;

#[test]
fn a_serial_forward_starts_the_next_job_on_the_running_one_ack() {
    let mut queue = ForwardQueue::new();
    assert!(queue.push(Vec::new()).is_none());

    let first = queue.push(vec![("only".into(), 7)]).expect("first job");
    assert_eq!(first, ("only".to_owned(), 7));
    assert!(matches!(queue.ack("only"), ForwardStep::Finished));
    assert!(queue.current.is_none());

    let first = queue
        .push(vec![("a".into(), 1), ("b".into(), 2), ("c".into(), 3)])
        .expect("first job");
    assert_eq!(first, ("a".to_owned(), 1));
    // A second batch waits behind the running one, in order.
    assert!(queue.push(vec![("d".into(), 4)]).is_none());
    assert!(matches!(queue.ack("other"), ForwardStep::Ignore));
    assert_eq!(queue.current.as_deref(), Some("a"));

    let ForwardStep::Next { id, payload } = queue.ack("a") else {
        panic!("the running job's ack starts the next one");
    };
    assert_eq!((id.as_str(), payload), ("b", 2));
    // A failed send reports the same ack; a stall would leave current as b.
    let ForwardStep::Next { id, payload } = queue.ack("b") else {
        panic!("a failed send still starts the next job");
    };
    assert_eq!((id.as_str(), payload), ("c", 3));
    let ForwardStep::Next { id, payload } = queue.ack("c") else {
        panic!("the batch queued behind it follows");
    };
    assert_eq!((id.as_str(), payload), ("d", 4));
    assert!(matches!(queue.ack("d"), ForwardStep::Finished));
    assert!(queue.current.is_none());
    assert!(queue.remaining.is_empty());
}

/// A locked chat takes what is written in it, but never a forward.
#[test]
fn locked_chats_accept_sends_but_not_forwards() {
    let (mut worker, _events, _inbox, _wa) = worker();
    worker.privacy.ready = true;
    worker
        .archive
        .upsert_chat(&Chat::new(PEER.to_owned(), "Fixture".to_owned()))
        .unwrap();
    worker.archive.set_locked(PEER, true).unwrap();
    assert!(worker.destination_writable(PEER));
    assert!(!worker.forward_writable(PEER));
}

/// A later lock, departure, or privacy reset prevents a queued send and
/// leaves an explicit failure, without blocking other authorized recipients.
#[test]
fn queued_forwards_recheck_destination_authority_before_starting() {
    for unavailable in ["locked", "left", "read-only", "privacy"] {
        let (mut worker, _events, _inbox, _wa) = worker();
        worker.privacy.ready = true;
        let chat = Chat::new(PEER.to_owned(), "Fixture".to_owned());
        worker.archive.upsert_chat(&chat).unwrap();
        let mut queue = ForwardQueue::new();
        let payload = || (PEER.to_owned(), Jid::pn(PEER), wa::Message::default(), None);
        queue
            .push(vec![
                ("running".to_owned(), payload()),
                ("queued".to_owned(), payload()),
            ])
            .unwrap();
        worker.forward_queue = Some(queue);
        worker.store_message(
            Message {
                status: Delivery::Pending,
                ..own_message("queued", 1)
            },
            None,
            None,
        );
        match unavailable {
            "locked" => worker.archive.set_locked(PEER, true).unwrap(),
            "left" => worker.archive.set_left(PEER, true).unwrap(),
            "read-only" => {
                worker
                    .archive
                    .set_group_info(PEER, None, &[], true)
                    .unwrap();
            }
            _ => worker.privacy.ready = false,
        }
        assert!(
            worker.next_writable_forward("running").is_none(),
            "{unavailable}"
        );
        assert!(worker.forward_queue.is_none());
        assert_eq!(
            worker
                .archive
                .message(PEER, "queued")
                .unwrap()
                .unwrap()
                .status,
            Delivery::Failed
        );
    }
    let (mut worker, events, _inbox, _wa) = worker();
    worker.privacy.ready = true;
    let mut queue = ForwardQueue::new();
    let blocked = "blocked@s.whatsapp.net".to_owned();
    let chat = Chat::new(blocked.clone(), "Fixture".to_owned());
    worker.archive.upsert_chat(&chat).unwrap();
    worker.archive.set_locked(&blocked, true).unwrap();
    queue
        .push(vec![
            (
                "running".to_owned(),
                (PEER.to_owned(), Jid::pn(PEER), wa::Message::default(), None),
            ),
            (
                "blocked".to_owned(),
                (
                    blocked.clone(),
                    Jid::pn(&blocked),
                    wa::Message::default(),
                    None,
                ),
            ),
            (
                "blocked-second".to_owned(),
                (
                    blocked.clone(),
                    Jid::pn(&blocked),
                    wa::Message::default(),
                    None,
                ),
            ),
            (
                "allowed".to_owned(),
                (PEER.to_owned(), Jid::pn(PEER), wa::Message::default(), None),
            ),
        ])
        .unwrap();
    worker.forward_queue = Some(queue);
    let (id, job) = worker
        .next_writable_forward("running")
        .expect("the next authorized recipient");
    assert_eq!(id, "allowed");
    assert_eq!(job.0, PEER);
    let errors = std::iter::from_fn(|| events.try_recv().ok())
            .filter(|event| matches!(event, Event::Error(reason) if reason == "This conversation is read-only in CosmicZap"))
            .count();
    assert_eq!(errors, 1, "skipped jobs report one error per advance");
    assert_eq!(
        worker.forward_queue.as_ref().unwrap().current.as_deref(),
        Some("allowed")
    );
}

/// Stores a text whose raw protobuf carries `score`, or none at all.
fn store_forwarded(worker: &Worker, id: &str, score: Option<u32>) {
    let raw = score.map(|score| {
        let mut context = wa::ContextInfo::default();
        context.is_forwarded = Some(true);
        context.forwarding_score = Some(score);
        wa::Message::text_with_context("Forwarded fixture", context).encode_to_vec()
    });
    worker
        .archive
        .insert_message(&own_message(id, 1), raw.as_deref())
        .unwrap();
}

/// WhatsApp lets a message forwarded many times go to one chat at a time,
/// judged from the score in the archived protobuf.
#[test]
fn the_forwarding_limit_follows_the_forwarding_score() {
    let (worker, _events, _inbox, _wa) = worker();
    store_forwarded(&worker, "plain", None);
    store_forwarded(&worker, "twice", Some(4));
    store_forwarded(&worker, "many", Some(5));
    store_forwarded(&worker, "sentinel", Some(127));
    let limit = |ids: &[&str]| {
        worker.forward_limit(
            PEER,
            &ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(limit(&["plain"]), 5);
    assert_eq!(limit(&["twice"]), 5);
    assert_eq!(limit(&["missing"]), 5);
    assert_eq!(limit(&["many"]), 1);
    assert_eq!(limit(&["sentinel"]), 1);
    assert_eq!(
        limit(&["plain", "sentinel"]),
        1,
        "one such message is enough"
    );
}

#[tokio::test]
async fn a_batch_over_the_forwarding_limit_is_refused_whole() {
    for (score, recipients) in [(Some(127), 2), (None, 6)] {
        let (mut worker, events, _inbox, _wa) = worker();
        worker.privacy.ready = true;
        store_forwarded(&worker, "source", score);
        let to_chats: Vec<ChatId> = (0..recipients)
            .map(|index| format!("1555000{index:04}@s.whatsapp.net"))
            .collect();
        worker
            .handle_command(Command::Forward {
                from_chat: PEER.into(),
                messages: vec!["source".into()],
                to_chats: to_chats.clone(),
            })
            .await;
        let errors: Vec<String> = events
            .try_iter()
            .filter_map(|event| match event {
                Event::Error(error) => Some(error),
                _ => None,
            })
            .collect();
        let expected = if score.is_some() {
            "Messages forwarded many times can be forwarded to only one chat"
        } else {
            "Messages can be forwarded to up to 5 chats at once"
        };
        assert_eq!(errors, [expected]);
        for chat in &to_chats {
            assert!(worker.archive.messages(chat, None, 10).unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn the_forwarding_limit_is_answered_for_the_dialog() {
    let (mut worker, events, _inbox, _wa) = worker();
    store_forwarded(&worker, "many", Some(127));
    worker
        .handle_command(Command::ForwardLimit {
            from_chat: PEER.into(),
            messages: vec!["many".into()],
        })
        .await;
    assert!(events.try_iter().any(|event| matches!(
        event,
        Event::ForwardLimit { from_chat, messages, limit: 1 }
            if from_chat == PEER && messages == ["many"]
    )));
}

/// A batch belongs to the session that was sending it. The proxy-change
/// reconnect stops the bot and starts another, and every send is its own
/// task, so one can report its tick after the stop, inside the window the
/// connection teardown waits for. Dropping the queue with the session is
/// what keeps that tick from resuming the batch through the one after it.
#[tokio::test]
async fn stopping_the_bot_drops_a_running_forward_batch() {
    let (mut worker, _events, _inbox, _wa) = worker();
    let to_chat = PEER.to_owned();
    let jid = Jid::pn(PEER);
    let mut queue = ForwardQueue::new();
    let running = queue
        .push(vec![
            (
                "a".to_owned(),
                (to_chat.clone(), jid.clone(), wa::Message::default(), None),
            ),
            (
                "b".to_owned(),
                (to_chat.clone(), jid.clone(), wa::Message::default(), None),
            ),
        ])
        .expect("the first job of the batch");
    assert_eq!(running.0, "a");
    worker.forward_queue = Some(queue);
    for id in ["a", "b"] {
        let pending = Message {
            status: Delivery::Pending,
            ..own_message(id, 1)
        };
        worker.store_message(pending, None, None);
    }

    worker.stop_bot().await;

    // Nothing resends a pending message, so the one that never started is
    // failed, visibly; the running one still reports for itself.
    let status = |worker: &Worker, id| {
        worker
            .archive
            .message(PEER, id)
            .expect("read")
            .expect("stored")
            .status
    };
    assert_eq!(status(&worker, "b"), Delivery::Failed);
    assert_eq!(status(&worker, "a"), Delivery::Pending);

    assert!(
        worker.forward_queue.is_none(),
        "the batch goes with the session that was sending it"
    );
    // The stale tick therefore has nothing to advance, whichever job it
    // names: the queue it belonged to is gone.
    worker.advance_serial_forward("a");
    assert!(worker.forward_queue.is_none());
}
