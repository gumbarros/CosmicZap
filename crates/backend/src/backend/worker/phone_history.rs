//! Older messages asked of the phone, one request at a time.

use super::*;

/// Phone history-request timeout.
pub(super) const PHONE_PATIENCE: Duration = Duration::from_secs(30);

/// Phone history-request batch size.
pub(super) const PHONE_BATCH: i32 = 50;

/// `HistorySync.sync_type` for on-demand history responses.
pub(super) const ON_DEMAND: i32 = 6;

/// A phone-history request waiting for its chunk.
pub(super) struct OlderRequest {
    pub(super) asked: Instant,
    /// The oldest archived message when it was asked.
    pub(super) before: super::super::PageKey,
    /// Whether the reader asked by scrolling to the top. Only these report a
    /// phone that does not answer.
    pub(super) explicit: bool,
    /// Asked by the background prefetch: its answer fills the archive without
    /// moving the view or counting against the phone. A reader who asks for
    /// the same chat while it waits takes it over.
    pub(super) background: bool,
    /// Tells this request's send result from a later request's.
    pub(super) serial: u64,
    /// The id the request went out under, once the send returns. The phone's
    /// answer names it, which is how the answer is matched to the request.
    pub(super) request: Option<String>,
}

/// A request that timed out, kept in case its answer still arrives.
pub(super) struct LateOlder {
    pub(super) chat: ChatId,
    pub(super) serial: u64,
    pub(super) background: bool,
    pub(super) request: Option<String>,
}

/// How many timed-out requests are remembered for a late answer.
pub(super) const LATE_OLDER_LIMIT: usize = 32;

/// The request an on-demand history answer belongs to.
#[derive(Debug, PartialEq)]
pub(super) enum AnswerOwner {
    /// The chat's request still waiting.
    Pending,
    /// A request that timed out, by its place in `late_older`.
    Late(usize),
    /// No request here asked for it.
    Unclaimed,
}
