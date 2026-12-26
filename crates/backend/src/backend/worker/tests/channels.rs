//! Channels and their server state.

use super::*;

#[tokio::test]
async fn newsletter_sends_are_rejected_before_reaching_the_client() {
    let (mut worker, events, _, _) = receipt_tests::worker();
    worker
        .handle_command(Command::SendText {
            chat: "fixture@newsletter".into(),
            text: "Fixture".into(),
            quoting: None,
            mentions: Vec::new(),
            preview: None,
        })
        .await;
    assert!(matches!(events.try_recv().unwrap(), Event::Error(_)));
}

#[tokio::test]
async fn channel_mutes_from_the_server_mirror_into_the_archive() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const MUTED: &str = "1@newsletter";
    const UNMUTED: &str = "2@newsletter";
    worker.archive.ensure_chat(MUTED, "Muted").unwrap();
    worker.archive.ensure_chat(UNMUTED, "Unmuted").unwrap();
    worker.archive.set_muted(UNMUTED, Some(0)).unwrap();
    worker
        .handle_command(Command::ChannelMutes(vec![
            (MUTED.into(), true),
            (UNMUTED.into(), false),
            ("unknown@newsletter".into(), true),
        ]))
        .await;
    let now = crate::util::now();
    assert!(worker.archive.chat(MUTED).unwrap().unwrap().muted(now));
    assert!(!worker.archive.chat(UNMUTED).unwrap().unwrap().muted(now));
    assert!(worker.archive.chat("unknown@newsletter").unwrap().is_none());
}

#[tokio::test]
async fn channel_names_from_the_server_replace_the_bare_id_and_stay() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const CHANNEL: &str = "120363000000000001@newsletter";
    worker
        .archive
        .ensure_chat(CHANNEL, &fallback_name(CHANNEL))
        .unwrap();
    worker
        .handle_command(Command::ChannelNames {
            generation: worker.channel_list_generation,
            names: vec![
                (CHANNEL.into(), "Fixture news".into()),
                ("unknown@newsletter".into(), "Elsewhere".into()),
            ],
        })
        .await;
    let name = |worker: &Worker| worker.archive.chat(CHANNEL).unwrap().unwrap().name;
    assert_eq!(name(&worker), "Fixture news");
    assert!(worker.archive.chat("unknown@newsletter").unwrap().is_none());
    // A later message or contact update must not put the id back.
    worker.ensure_chat(CHANNEL, None);
    worker.refresh_chat_name(CHANNEL);
    assert_eq!(name(&worker), "Fixture news");
}

#[tokio::test]
async fn empty_channels_we_do_not_follow_are_dropped() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const FOLLOWED: &str = "1@newsletter";
    const EMPTY: &str = "2@newsletter";
    const ACTIVE: &str = "3@newsletter";
    const GROUP: &str = "1-2@g.us";
    for id in [FOLLOWED, EMPTY, ACTIVE, GROUP] {
        worker.archive.ensure_chat(id, &fallback_name(id)).unwrap();
    }
    worker
        .archive
        .touch_activity(ACTIVE, 1_700_000_000)
        .unwrap();
    const UNNAMED: &str = "4@newsletter";
    worker
        .archive
        .ensure_chat(UNNAMED, &fallback_name(UNNAMED))
        .unwrap();
    worker
        .handle_command(Command::ChannelNames {
            generation: worker.channel_list_generation,
            names: vec![
                (FOLLOWED.into(), "Fixture news".into()),
                (UNNAMED.into(), " ".into()),
            ],
        })
        .await;
    let kept = |id| worker.archive.chat(id).unwrap().is_some();
    assert!(kept(FOLLOWED));
    assert!(kept(UNNAMED), "a followed channel without a name stays");
    assert_eq!(
        worker.archive.chat(UNNAMED).unwrap().unwrap().name,
        fallback_name(UNNAMED),
        "a blank name renames nothing"
    );
    assert!(!kept(EMPTY), "an empty channel we do not follow goes");
    assert!(kept(ACTIVE), "a channel that held messages stays");
    assert!(kept(GROUP), "only channels are affected");
}

#[tokio::test]
async fn an_earlier_connection_channel_list_changes_nothing() {
    let (mut worker, _events, _, _) = receipt_tests::worker();
    const CHANNEL: &str = "1@newsletter";
    const EMPTY: &str = "2@newsletter";
    worker
        .archive
        .ensure_chat(CHANNEL, &fallback_name(CHANNEL))
        .unwrap();
    worker
        .archive
        .ensure_chat(EMPTY, &fallback_name(EMPTY))
        .unwrap();
    let stale = worker.channel_list_generation;
    worker.channel_list_generation = stale.wrapping_add(1);
    worker
        .handle_command(Command::ChannelNames {
            generation: stale,
            names: vec![(CHANNEL.into(), "Old name".into())],
        })
        .await;
    assert_eq!(
        worker.archive.chat(CHANNEL).unwrap().unwrap().name,
        fallback_name(CHANNEL)
    );
    assert!(worker.archive.chat(EMPTY).unwrap().is_some());
}
