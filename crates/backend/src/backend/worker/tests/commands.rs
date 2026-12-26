//! The command queue around searches, locks and shutdowns.

use super::*;

/// A shutdown queued behind a search keeps the commands before it, which
/// is how an unsent draft survives quitting while the search was scanning.
#[test]
fn a_shutdown_behind_a_search_keeps_the_commands_queued_before_it() {
    let behind = behind_a_search(vec![
        Command::SearchMessages { query: "a".into() },
        Command::SearchMessages { query: "ab".into() },
        Command::SaveDraft {
            chat: "1@s.whatsapp.net".into(),
            text: "unsent".into(),
        },
        Command::Shutdown,
    ]);
    assert!(behind.shutdown, "the shutdown is reported after the rest");
    assert!(behind.pending.is_none(), "a shutdown drops the scan");
    assert!(
        matches!(
            behind.run.as_slice(),
            [Command::SaveDraft { text, .. }] if text == "unsent"
        ),
        "the draft queued before the shutdown still runs: {:?}",
        behind.run
    );
}

/// Devices picked while the archive opened reach the worker before the link starts, and the
/// newest pick wins, while the other commands stay queued.
#[tokio::test]
async fn devices_picked_before_the_link_starts_apply_first() {
    let (sender, mut inbox) = mpsc::unbounded_channel();
    let older = crate::settings::DevicePreferences {
        microphone: Some("old-mic".into()),
        ..Default::default()
    };
    let newer = crate::settings::DevicePreferences {
        microphone: Some("new-mic".into()),
        ..Default::default()
    };
    sender.send(Command::SetPreferredDevices(older)).unwrap();
    sender.send(Command::Reconnect).unwrap();
    sender
        .send(Command::SetPreferredDevices(newer.clone()))
        .unwrap();
    let mut early: VecDeque<Command> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
    assert_eq!(newest_device_preferences(&early), Some(newer));
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::SetPreferredDevices(_))
    ));
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::Reconnect)
    ));
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::SetPreferredDevices(_))
    ));
    sender.send(Command::Shutdown).unwrap();
    assert!(matches!(
        next_command(&mut early, &mut inbox).await,
        Some(Command::Shutdown)
    ));
}

#[test]
fn settings_sent_while_the_archive_is_locked_are_kept() {
    let mut kept = VecDeque::new();
    for command in [
        Command::SetDownloadFolder(Some("old".into())),
        Command::SetKeepChatsArchived(false),
        Command::SearchMessages { query: "a".into() },
        Command::SetDownloadFolder(Some("new".into())),
    ] {
        keep_locked_setting(&mut kept, command);
    }
    assert_eq!(kept.len(), 2, "only the newest of each setting is kept");
    assert!(matches!(kept[0], Command::SetKeepChatsArchived(false)));
    assert!(matches!(
        &kept[1],
        Command::SetDownloadFolder(Some(folder)) if folder == std::path::Path::new("new")
    ));
}

/// Removing the account ends the worker and the window joins it, so a
/// scan queued behind the removal is dropped rather than freezing it.
#[test]
fn a_search_behind_an_account_removal_is_dropped() {
    let behind = behind_a_search(vec![
        Command::SearchMessages { query: "a".into() },
        Command::RemoveAccount,
    ]);
    assert!(behind.removed, "the removal is reported");
    assert!(behind.pending.is_none(), "the removal drops the scan");
    assert!(
        matches!(behind.run.as_slice(), [Command::RemoveAccount]),
        "the removal itself still runs: {:?}",
        behind.run
    );
}

/// Nothing in the queue ends the worker: the newest search runs.
#[test]
fn a_queue_that_does_not_end_the_worker_keeps_the_newest_search() {
    let behind = behind_a_search(vec![
        Command::SearchMessages { query: "a".into() },
        Command::SearchMessages { query: "ab".into() },
    ]);
    assert_eq!(behind.pending.as_deref(), Some("ab"));
    assert!(behind.run.is_empty(), "{:?}", behind.run);
}
