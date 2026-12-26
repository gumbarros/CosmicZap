//! Notice a link that is still open but no longer carries anything.
//!
//! After a suspend, or a network change underneath it, a TCP connection can
//! stay established while nothing arrives, and a write into it can wait
//! forever for buffer space. whatsapp-rust's keepalive sends its ping through
//! that same write, and its answer deadline only starts once the write has
//! finished, so a wedged write silences the keepalive and its dead-socket
//! watchdog alike: no error, no disconnect, no reconnect (issue #177).
//!
//! The system says when it woke up (fastframe-power's
//! `Event::Resumed`, which the app hands every account as
//! `Command::Resumed`), and the worker reconnects then. The worker's tick
//! also asks this watch and reconnects through the library when it says so:
//!
//! - Has nothing at all arrived for longer than a working link allows? The
//!   library pings an idle link every 15 to 30 seconds, so its answers alone
//!   keep the received-frame counter moving. A network change can wedge a
//!   link without any sleep, and a wake the system did not report is caught
//!   here too.
//! - Does the interface still say connected after the client's socket went
//!   away? Request a reconnect on the first check, even if buffered traffic
//!   keeps the received-frame counter moving.

use std::time::{Duration, Instant};

/// Longest a connected link may go without receiving a single frame. A
/// working one answers a keepalive at least every minute or so.
pub(super) const SILENCE_LIMIT: Duration = Duration::from_secs(120);

/// Check the link every five seconds, without another delay after socket loss.
pub(super) const CHECK_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Healthy,
    /// Nothing arrived for this long.
    Silent(Duration),
    /// The interface still says connected, but the client's socket is gone.
    SocketLost,
}

#[derive(Default)]
pub(super) struct LinkWatch {
    /// The received-frame count, and when it was first seen at that value.
    frames: Option<(u64, Instant)>,
}

impl LinkWatch {
    /// Checks the link at a tick. `frames_received` is the library's
    /// cumulative received-frame count while the link is connected, `None`
    /// otherwise. `socket_connected` is the client's current transport state,
    /// independent of the last connection event. A verdict other than `Healthy`
    /// asks for a reconnect and restarts the corresponding timer.
    pub fn check(
        &mut self,
        now: Instant,
        frames_received: Option<u64>,
        socket_connected: bool,
    ) -> Verdict {
        let Some(frames) = frames_received else {
            self.frames = None;
            return Verdict::Healthy;
        };
        if !socket_connected {
            // Buffered inbound traffic must not postpone recovery of a socket
            // that the send guard already considers disconnected.
            self.frames = Some((frames, now));
            return Verdict::SocketLost;
        }
        match self.frames {
            Some((seen, since)) if seen == frames => {
                let quiet = now.saturating_duration_since(since);
                if quiet >= SILENCE_LIMIT {
                    self.frames = Some((frames, now));
                    return Verdict::Silent(quiet);
                }
            }
            _ => self.frames = Some((frames, now)),
        }
        Verdict::Healthy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = CHECK_INTERVAL;

    /// The monotonic clock, moved by hand.
    struct Clock {
        now: Instant,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                now: Instant::now(),
            }
        }

        fn advance(&mut self, by: Duration) {
            self.now += by;
        }

        fn check(&self, watch: &mut LinkWatch, frames: Option<u64>) -> Verdict {
            watch.check(self.now, frames, true)
        }
    }

    #[test]
    fn a_link_that_keeps_receiving_stays_healthy() {
        let mut clock = Clock::new();
        let mut watch = LinkWatch::default();
        for frames in 0..100 {
            assert_eq!(clock.check(&mut watch, Some(frames)), Verdict::Healthy);
            clock.advance(TICK);
        }
    }

    #[test]
    fn a_lost_socket_recovers_on_the_next_tick_even_with_buffered_frames() {
        let mut clock = Clock::new();
        let mut watch = LinkWatch::default();
        assert_eq!(TICK, Duration::from_secs(5));
        assert_eq!(clock.check(&mut watch, Some(1)), Verdict::Healthy);
        // A loss just after a healthy check is caught at the next tick.
        clock.advance(TICK);
        assert_eq!(watch.check(clock.now, Some(2), false), Verdict::SocketLost);
    }

    #[test]
    fn a_lost_socket_on_the_first_check_needs_no_previous_tick() {
        let clock = Clock::new();
        let mut watch = LinkWatch::default();
        assert_eq!(watch.check(clock.now, Some(1), false), Verdict::SocketLost);
    }

    #[test]
    fn a_known_disconnect_leaves_recovery_to_the_library() {
        let mut clock = Clock::new();
        let mut watch = LinkWatch::default();
        assert_eq!(clock.check(&mut watch, Some(1)), Verdict::Healthy);
        for _ in 0..3 {
            clock.advance(TICK);
            assert_eq!(watch.check(clock.now, None, false), Verdict::Healthy);
        }
        assert_eq!(clock.check(&mut watch, Some(2)), Verdict::Healthy);
    }

    #[test]
    fn a_link_that_receives_nothing_is_reconnected_once_per_limit() {
        let mut clock = Clock::new();
        let mut watch = LinkWatch::default();
        assert_eq!(clock.check(&mut watch, Some(7)), Verdict::Healthy);
        let mut waited = Duration::ZERO;
        while waited + TICK < SILENCE_LIMIT {
            clock.advance(TICK);
            waited += TICK;
            assert_eq!(clock.check(&mut watch, Some(7)), Verdict::Healthy);
        }
        clock.advance(TICK);
        assert_eq!(
            clock.check(&mut watch, Some(7)),
            Verdict::Silent(SILENCE_LIMIT)
        );
        // The reconnect gets a full limit of its own before the next verdict.
        clock.advance(TICK);
        assert_eq!(clock.check(&mut watch, Some(7)), Verdict::Healthy);
    }

    #[test]
    fn silence_is_only_counted_while_connected() {
        let mut clock = Clock::new();
        let mut watch = LinkWatch::default();
        assert_eq!(clock.check(&mut watch, Some(3)), Verdict::Healthy);
        clock.advance(SILENCE_LIMIT);
        assert_eq!(clock.check(&mut watch, None), Verdict::Healthy);
        // Connecting again starts the count afresh, even at the same total.
        clock.advance(TICK);
        assert_eq!(clock.check(&mut watch, Some(3)), Verdict::Healthy);
        clock.advance(SILENCE_LIMIT - TICK);
        assert_eq!(clock.check(&mut watch, Some(3)), Verdict::Healthy);
    }

    #[test]
    fn a_slow_worker_is_not_silence() {
        let mut clock = Clock::new();
        let mut watch = LinkWatch::default();
        assert_eq!(clock.check(&mut watch, Some(1)), Verdict::Healthy);
        clock.advance(Duration::from_secs(300));
        assert_eq!(clock.check(&mut watch, Some(2)), Verdict::Healthy);
    }

    #[test]
    fn a_long_gap_without_frames_is_silence() {
        let mut clock = Clock::new();
        let mut watch = LinkWatch::default();
        assert_eq!(clock.check(&mut watch, Some(1)), Verdict::Healthy);
        clock.advance(Duration::from_secs(1_560));
        assert_eq!(
            clock.check(&mut watch, Some(1)),
            Verdict::Silent(Duration::from_secs(1_560))
        );
    }
}
