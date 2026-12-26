//! Performance measurements on offline demo and synthetic data, run by hand:
//!
//! ```sh
//! cargo test --release --locked --features demo --lib demo::perf -- --ignored --nocapture --test-threads=1
//! ```

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::{apply_flags, tests::app};

fn thread_cpu() -> Duration {
    #[cfg(target_os = "linux")]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: clock_gettime writes one timespec we own.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Duration::ZERO
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The app in the tray: each tick's CPU and the wait it asks the shell for,
/// summed over a simulated minute.
#[test]
#[ignore = "performance measurement, run by hand"]
fn perf_hidden() {
    use crate::app::host::Host;
    use crate::backend::Waker;

    const FRAME: Duration = Duration::from_millis(15);
    const MINUTE: Duration = Duration::from_secs(60);
    println!("PERF-BEGIN hidden");
    for (label, typing) in [("hidden", false), ("hidden-contact-typing", true)] {
        let mut app = app();
        if typing {
            apply_flags(&mut app, Some("typers"));
        } else {
            app.typing.clear();
        }
        app.window_hidden = true;
        let (send, receive) = std::sync::mpsc::channel();
        let host = Host::new(&Waker::default(), move |delay| {
            let _ = send.send(delay);
        });
        let mut simulated = Duration::ZERO;
        let mut ticks = 0usize;
        let mut cpu = Duration::ZERO;
        let mut waits = BTreeMap::<u128, usize>::new();
        while simulated < MINUTE {
            let t = thread_cpu();
            app.host_headless(&host);
            cpu += thread_cpu() - t;
            // The COSMIC loop waits for the earliest request, or a worker
            // event. An idle loop can sleep for all of the remaining sample.
            let remaining = MINUTE - simulated;
            let wait = receive
                .try_iter()
                .min()
                .map_or(remaining, |delay| delay.max(FRAME).min(remaining));
            *waits.entry(wait.as_millis()).or_default() += 1;
            simulated += wait;
            ticks += 1;
        }
        println!(
            "HIDDEN\t{label}\tticks_per_min={ticks}\tcpu_ms_per_min={:.3}\tcpu_us_per_tick={:.1}\twaits_ms={waits:?}",
            ms(cpu),
            cpu.as_secs_f64() * 1e6 / ticks as f64
        );
    }
    println!("PERF-END hidden");
}

/// The archive queries the worker's 5 s tick runs, on an encrypted archive
/// of 5000 chats and 20000 settled poll votes.
#[test]
#[ignore = "performance measurement, run by hand"]
fn perf_worker_tick_queries() {
    use crate::archive::Archive;
    use crate::archive::PollVote;
    let root = tempfile::Builder::new()
        .prefix("cosmiczap-perf-archive-")
        .tempdir()
        .unwrap();
    let archive =
        Archive::open_encrypted_for_test(&root.path().join("archive.db"), &[7u8; 32]).unwrap();
    archive.begin_batch().unwrap();
    for n in 0..5000 {
        let chat = crate::model::Chat::new(
            format!("4915{n:08}@s.whatsapp.net"),
            format!("Synthetic contact {n}"),
        );
        archive.upsert_chat(&chat).unwrap();
    }
    for n in 0..20000i64 {
        archive
            .save_poll_vote(&PollVote {
                chat: format!("4915{:08}@s.whatsapp.net", n % 5000),
                poll: format!("poll-{}", n % 300),
                voter: format!("voter-{n}"),
                sender: format!("voter-{n}"),
                update_id: format!("update-{n}"),
                at: n,
                from_me: false,
                choices: Some(vec![0]),
                encrypted: Some(vec![1, 2, 3]),
            })
            .unwrap();
    }
    archive.end_batch().unwrap();
    for run in 0..3 {
        let t = Instant::now();
        let mut rows = 0;
        for _ in 0..100 {
            rows += archive.pending_reads().unwrap().len();
            rows += archive.pending_unreads().unwrap().len();
            rows += archive.pending_poll_votes(8).unwrap().len();
            let _ = archive.favorites_synced_at().unwrap();
            let _ = archive.pending_favorites().unwrap();
        }
        println!(
            "WORKER-TICK\trun={run}\tqueries_per_tick_us={:.1}\trows={rows}",
            t.elapsed().as_secs_f64() * 1e6 / 100.0
        );
    }
}
