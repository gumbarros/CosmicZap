//! Reads call records and missed-call notices.

use super::*;

/// What a call-log record says became of a call; `None` for a call that has
/// not happened yet or is still going on.
pub fn record_status(
    record: &wa::CallLogRecord,
    from_me: bool,
) -> Option<crate::model::CallStatus> {
    use crate::model::CallStatus as Status;
    use wa::call_log_record::CallResult;
    Some(match record.call_result? {
        CallResult::CONNECTED => Status::Answered,
        CallResult::REJECTED => Status::Declined,
        CallResult::ACCEPTEDELSEWHERE => Status::AnsweredElsewhere,
        CallResult::MISSED => Status::Missed,
        CallResult::CANCELLED | CallResult::ABANDONED | CallResult::UNAVAILABLE => {
            if from_me {
                Status::NoAnswer
            } else {
                Status::Missed
            }
        }
        CallResult::INVALID | CallResult::FAILED => Status::Failed,
        CallResult::UPCOMING | CallResult::ONGOING => return None,
        _ => return None,
    })
}

/// A call-log message in a chat, as WhatsApp files a call there.
pub(crate) fn call_log_content(log: &wa::message::CallLogMessage) -> Content {
    use crate::model::CallStatus as Status;
    use wa::message::call_log_message::CallOutcome;
    let status = match log.call_outcome {
        Some(CallOutcome::CONNECTED) | None => Status::Answered,
        Some(CallOutcome::REJECTED) => Status::Declined,
        Some(CallOutcome::ACCEPTED_ELSEWHERE) => Status::AnsweredElsewhere,
        Some(CallOutcome::FAILED) => Status::Failed,
        Some(CallOutcome::ONGOING) => Status::Answered,
        // Missed, silenced while Do Not Disturb was on or for an unknown
        // caller: either way nobody answered.
        _ => Status::Missed,
    };
    let group = log.participants.len() > 1;
    let participants = if group {
        counted_people(
            log.participants
                .iter()
                .filter(|participant| participant.call_outcome == Some(CallOutcome::CONNECTED))
                .filter_map(|participant| participant.jid.as_deref()),
            account_was_on_call(status),
        )
    } else {
        None
    };
    Content::Call {
        video: log.is_video.unwrap_or(false),
        status,
        duration: log.duration_secs.unwrap_or(0).max(0) as u64,
        group,
        participants,
    }
}

/// Whether this account was on the call: answered here or on another of its devices, or cut off
/// after the call was up. One that only rang, one refused, and one that never connected did not
/// put this account on it, and so must not be counted among the people who were.
pub fn account_was_on_call(status: crate::model::CallStatus) -> bool {
    use crate::model::CallStatus as Status;
    matches!(
        status,
        Status::Answered | Status::AnsweredElsewhere | Status::ConnectionLost
    )
}

/// How many people a call's own record says were on it: the people it lists as having connected,
/// each counted once, plus this account when the record says it was on the call.
///
/// A record can list a person's device more than once, so the ids are compared without their
/// device suffix. Only the count comes back: who was on the call is never kept.
pub fn counted_people<'a>(ids: impl Iterator<Item = &'a str>, ours: bool) -> Option<u32> {
    let mut people: Vec<String> = Vec::new();
    for id in ids {
        let Ok(jid) = id.parse::<Jid>() else {
            continue;
        };
        let person = jid.to_non_ad_string();
        if !people.contains(&person) {
            people.push(person);
        }
    }
    let count = people.len() as u32 + u32::from(ours);
    (count > 0).then_some(count)
}

/// A missed call the phone filed as a bare notice in a chat's history.
pub(crate) fn missed_call_stub(stub: wa::web_message_info::StubType) -> Option<Content> {
    use wa::web_message_info::StubType;
    let (video, group) = match stub {
        StubType::CALL_MISSED_VOICE => (false, false),
        StubType::CALL_MISSED_VIDEO => (true, false),
        StubType::CALL_MISSED_GROUP_VOICE => (false, true),
        StubType::CALL_MISSED_GROUP_VIDEO => (true, true),
        _ => return None,
    };
    Some(Content::Call {
        video,
        status: crate::model::CallStatus::Missed,
        duration: 0,
        group,
        // A notice that the call was missed carries no roster.
        participants: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phones_call_log_says_how_each_call_ended() {
        use crate::model::CallStatus as Status;
        use wa::call_log_record::CallResult;
        let record = |result| {
            let mut record = wa::CallLogRecord::default();
            record.call_result = result;
            record
        };
        assert_eq!(
            record_status(&record(Some(CallResult::CONNECTED)), true),
            Some(Status::Answered)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::REJECTED)), false),
            Some(Status::Declined)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::ACCEPTEDELSEWHERE)), false),
            Some(Status::AnsweredElsewhere)
        );
        // A call nobody picked up: unanswered when we placed it, missed when
        // it rang here.
        assert_eq!(
            record_status(&record(Some(CallResult::CANCELLED)), true),
            Some(Status::NoAnswer)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::CANCELLED)), false),
            Some(Status::Missed)
        );
        assert_eq!(
            record_status(&record(Some(CallResult::FAILED)), true),
            Some(Status::Failed)
        );
        // Calls still to come or still going on are not filed yet.
        assert_eq!(
            record_status(&record(Some(CallResult::ONGOING)), true),
            None
        );
        assert_eq!(record_status(&record(None), true), None);
    }

    #[test]
    fn a_call_log_message_reads_as_a_call() {
        use wa::message::call_log_message::CallOutcome;
        let mut log = wa::message::CallLogMessage::default();
        log.is_video = Some(true);
        log.call_outcome = Some(CallOutcome::CONNECTED);
        log.duration_secs = Some(754);
        assert!(matches!(
            call_log_content(&log),
            Content::Call {
                video: true,
                status: crate::model::CallStatus::Answered,
                duration: 754,
                group: false,
                participants: None,
            }
        ));
        let mut missed = wa::message::CallLogMessage::default();
        missed.call_outcome = Some(CallOutcome::MISSED);
        assert!(matches!(
            call_log_content(&missed),
            Content::Call {
                video: false,
                status: crate::model::CallStatus::Missed,
                duration: 0,
                ..
            }
        ));
    }

    /// How many people a call's own record says were on it: the ids it lists as connected, each
    /// person once, plus this account when the record says it was on the call. A record that names
    /// nobody leaves the entry without a count rather than with zero people.
    #[test]
    fn a_records_people_are_counted_once_each() {
        let ids = [
            "4917000000001@lid",
            "4917000000001:4@lid",
            "not a jid",
            "4917000000002@s.whatsapp.net",
        ];
        assert_eq!(
            counted_people(ids.into_iter(), false),
            Some(2),
            "the same person under two device ids is one person, and a malformed id is nobody"
        );
        assert_eq!(
            counted_people(ids.into_iter(), true),
            Some(3),
            "the account is one of the people on the call"
        );
        assert_eq!(counted_people(["not a jid"].into_iter(), false), None);
        assert_eq!(counted_people(std::iter::empty(), false), None);
        assert_eq!(counted_people(std::iter::empty(), true), Some(1));
    }

    /// Whether the entry's own outcome puts this account on the call: a call that only rang, one
    /// refused, and one that never connected did not.
    #[test]
    fn only_an_answered_call_puts_this_account_on_it() {
        use crate::model::CallStatus as Status;
        for status in [
            Status::Answered,
            Status::AnsweredElsewhere,
            Status::ConnectionLost,
        ] {
            assert!(account_was_on_call(status), "{status:?}");
        }
        for status in [
            Status::Missed,
            Status::NoAnswer,
            Status::Declined,
            Status::DeclinedElsewhere,
            Status::Busy,
            Status::Failed,
        ] {
            assert!(!account_was_on_call(status), "{status:?}");
        }
    }

    /// A group's call-log message counts the people it lists as having connected, and only them:
    /// a member who refused, a member named twice, and an id that is not one are not people who
    /// were on the call.
    #[test]
    fn a_group_call_log_message_counts_who_connected() {
        use wa::message::call_log_message::{CallOutcome, CallParticipant};
        let participant = |jid: &str, outcome: CallOutcome| {
            let mut person = CallParticipant::default();
            person.jid = Some(jid.to_owned());
            person.call_outcome = Some(outcome);
            person
        };
        let mut log = wa::message::CallLogMessage::default();
        log.is_video = Some(true);
        log.call_outcome = Some(CallOutcome::CONNECTED);
        log.duration_secs = Some(754);
        log.participants = vec![
            participant("4917000000001@s.whatsapp.net", CallOutcome::CONNECTED),
            participant("4917000000001:4@s.whatsapp.net", CallOutcome::CONNECTED),
            participant("4917000000002@s.whatsapp.net", CallOutcome::REJECTED),
        ];
        assert!(
            matches!(
                call_log_content(&log),
                Content::Call {
                    group: true,
                    status: crate::model::CallStatus::Answered,
                    participants: Some(2),
                    ..
                }
            ),
            "we were on it and so was one other person: {:?}",
            call_log_content(&log)
        );

        // Nobody connected: a missed group call shows no count rather than zero people.
        let mut missed = wa::message::CallLogMessage::default();
        missed.call_outcome = Some(CallOutcome::MISSED);
        missed.participants = vec![
            participant("4917000000001@s.whatsapp.net", CallOutcome::REJECTED),
            participant("4917000000002@s.whatsapp.net", CallOutcome::REJECTED),
        ];
        assert!(matches!(
            call_log_content(&missed),
            Content::Call {
                group: true,
                status: crate::model::CallStatus::Missed,
                participants: None,
                ..
            }
        ));

        // A one-to-one call has nobody to count.
        let mut alone = wa::message::CallLogMessage::default();
        alone.call_outcome = Some(CallOutcome::CONNECTED);
        alone.participants = vec![participant(
            "4917000000001@s.whatsapp.net",
            CallOutcome::CONNECTED,
        )];
        assert!(matches!(
            call_log_content(&alone),
            Content::Call {
                group: false,
                participants: None,
                ..
            }
        ));
    }

    #[test]
    fn only_missed_call_notices_become_calls() {
        use wa::web_message_info::StubType;
        assert!(matches!(
            missed_call_stub(StubType::CALL_MISSED_GROUP_VIDEO),
            Some(Content::Call {
                video: true,
                group: true,
                status: crate::model::CallStatus::Missed,
                ..
            })
        ));
        assert!(matches!(
            missed_call_stub(StubType::CALL_MISSED_VOICE),
            Some(Content::Call {
                video: false,
                group: false,
                ..
            })
        ));
        assert!(missed_call_stub(StubType::GROUP_CREATE).is_none());
    }
}
