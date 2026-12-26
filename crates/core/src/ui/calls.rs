//! Call entries and grouping rules for the Calls history.
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{CallStatus, Content, Message};

/// One call, as its entry reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Whether this account placed the call.
    pub from_me: bool,
    pub video: bool,
    pub status: CallStatus,
    /// Seconds the call was up.
    pub duration: u64,
    pub group: bool,
    /// How many people were on a group call, this account counted once, from the entry's own
    /// record; `None` for a one-to-one call and for a group call whose record never named who
    /// took part. The Calls page's history row is where it is drawn.
    pub participants: Option<u32>,
}

impl Entry {
    /// The entry of a call message, if it is one.
    pub fn of(message: &Message) -> Option<Self> {
        match message.content {
            Content::Call {
                video,
                status,
                duration,
                group,
                participants,
            } => Some(Self {
                from_me: message.from_me,
                video,
                status,
                duration,
                group,
                participants,
            }),
            _ => None,
        }
    }

    /// Whether this was a call to us that nobody took.
    pub fn missed(&self) -> bool {
        self.status == CallStatus::Missed && !self.from_me
    }

    /// What the call was: "Missed voice call", "Video call", "Group voice call".
    pub fn title(&self, locale: Locale) -> String {
        let text = match (self.missed(), self.group, self.video) {
            (true, false, false) => gettext(locale, "Missed voice call"),
            (true, false, true) => gettext(locale, "Missed video call"),
            (true, true, false) => gettext(locale, "Missed group voice call"),
            (true, true, true) => gettext(locale, "Missed group video call"),
            (false, false, false) => gettext(locale, "Voice call"),
            (false, false, true) => gettext(locale, "Video call"),
            (false, true, false) => gettext(locale, "Group voice call"),
            (false, true, true) => gettext(locale, "Group video call"),
        };
        text.into_owned()
    }

    /// How it went: its length when it was up, else what became of it. A
    /// missed call says it in its title.
    pub fn detail(&self, locale: Locale) -> Option<String> {
        let text = match self.status {
            CallStatus::Answered if self.duration > 0 => {
                return Some(crate::util::call_length(locale, self.duration));
            }
            CallStatus::Answered | CallStatus::Missed => return None,
            CallStatus::AnsweredElsewhere => gettext(locale, "Answered on another device"),
            CallStatus::Declined => gettext(locale, "Declined"),
            CallStatus::DeclinedElsewhere => gettext(locale, "Declined on another device"),
            CallStatus::Busy => gettext(locale, "Busy"),
            CallStatus::Failed => gettext(locale, "Could not connect"),
            CallStatus::NoAnswer => gettext(locale, "No answer"),
            CallStatus::ConnectionLost => gettext(locale, "Connection lost"),
        };
        Some(text.into_owned())
    }
}

/// Calls that share one history row: consecutive calls with the same chat
/// that went the same way and ended alike, as WhatsApp folds them into one
/// row with a count. `calls` runs newest first, and so do the rows; each
/// row's first call is its newest.
pub fn rows(calls: &[Message]) -> Vec<Vec<&Message>> {
    let mut rows: Vec<Vec<&Message>> = Vec::new();
    for message in calls {
        let Some(entry) = Entry::of(message) else {
            continue;
        };
        let joins = rows.last().and_then(|row| row.last()).is_some_and(|last| {
            Entry::of(last).is_some_and(|before| {
                last.chat == message.chat
                    && before.from_me == entry.from_me
                    && before.missed() == entry.missed()
                    && before.group == entry.group
            })
        });
        match rows.last_mut() {
            Some(row) if joins => row.push(message),
            _ => rows.push(vec![message]),
        }
    }
    rows
}

fn call_is_visible(app: &App, message: &Message) -> bool {
    app.chat(&message.chat)
        .is_none_or(|chat| !chat.locked || app.locked_folder_open())
}

pub fn has_visible_calls(app: &App) -> bool {
    app.call_log_loaded
        && app
            .call_log
            .iter()
            .any(|message| call_is_visible(app, message))
}

/// How many people the new-call list offers as frequently contacted.
const FREQUENT: usize = 3;

/// The people called most often, most first, from the call history; the
/// newer call breaks a tie. Groups and ourselves stay out.
pub fn frequent(calls: &[Message], me: Option<&str>) -> Vec<String> {
    let mut counts: Vec<(String, usize, i64)> = Vec::new();
    for message in calls {
        if !matches!(
            crate::model::ChatKind::from_id(&message.chat),
            crate::model::ChatKind::Direct
        ) || me == Some(message.chat.as_str())
            || message.chat == crate::model::CALL_LINK_CHAT
        {
            continue;
        }
        match counts.iter_mut().find(|(chat, ..)| *chat == message.chat) {
            Some((_, count, newest)) => {
                *count += 1;
                *newest = (*newest).max(message.timestamp);
            }
            None => counts.push((message.chat.clone(), 1, message.timestamp)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
    counts
        .into_iter()
        .take(FREQUENT)
        .map(|(chat, ..)| chat)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADA: &str = "4917000000001@s.whatsapp.net";

    const GRACE: &str = "4917000000002@s.whatsapp.net";

    fn call(chat: &str, id: &str, from_me: bool, timestamp: i64, status: CallStatus) -> Message {
        Message {
            id: id.to_owned(),
            chat: chat.to_owned(),
            sender: chat.to_owned(),
            sender_name: None,
            from_me,
            timestamp,
            content: Content::Call {
                video: false,
                status,
                duration: 0,
                group: false,
                participants: None,
            },
            status: crate::model::Delivery::None,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            history_order: None,
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        }
    }

    #[test]
    fn alike_calls_in_a_row_fold_into_one_history_row() {
        let log = [
            call(ADA, "1", false, 60, CallStatus::Missed),
            call(ADA, "2", false, 50, CallStatus::Missed),
            call(ADA, "3", false, 40, CallStatus::Answered),
            call(GRACE, "4", true, 30, CallStatus::Answered),
            call(ADA, "5", false, 20, CallStatus::Answered),
        ];
        let rows: Vec<Vec<&str>> = rows(&log)
            .iter()
            .map(|row| row.iter().map(|call| call.id.as_str()).collect())
            .collect();
        assert_eq!(rows, [vec!["1", "2"], vec!["3"], vec!["4"], vec!["5"]]);
    }

    #[test]
    fn the_new_call_list_offers_the_people_called_most() {
        let log = [
            call(GRACE, "1", true, 60, CallStatus::Answered),
            call(ADA, "2", false, 50, CallStatus::Missed),
            call(ADA, "3", false, 40, CallStatus::Answered),
            call(
                "120363000000000000@g.us",
                "4",
                false,
                30,
                CallStatus::Missed,
            ),
            call("me@s.whatsapp.net", "5", true, 20, CallStatus::Answered),
            call(
                crate::model::CALL_LINK_CHAT,
                "6",
                true,
                10,
                CallStatus::Answered,
            ),
        ];
        assert_eq!(frequent(&log, Some("me@s.whatsapp.net")), [ADA, GRACE]);
    }

    fn group_entry(chat: &str, id: &str, count: Option<u32>) -> Message {
        let mut message = call(chat, id, true, 60, CallStatus::Answered);
        message.content = Content::Call {
            video: true,
            status: CallStatus::Answered,
            duration: 754,
            group: true,
            participants: count,
        };
        message
    }

    /// The count comes off the message, so a row shows what the entry that was filed holds.
    #[test]
    fn a_row_reads_the_count_off_the_entry_it_lists() {
        let message = group_entry("120363000000000009@g.us", "g", Some(4));
        let entry = Entry::of(&message).expect("a call entry");
        assert_eq!(entry.participants, Some(4));
        assert!(entry.group);
        let one_to_one = call(ADA, "1", true, 60, CallStatus::Answered);
        assert_eq!(Entry::of(&one_to_one).unwrap().participants, None);
    }
}
