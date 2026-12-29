//! Text and interaction rules shared by conversation views.
use std::collections::HashSet;
use std::path::Path;

use crate::Color32;
use crate::app::{App, Conversation};
use crate::markup;
use crate::model::{Action, Chat, ChatActivity, Content, Delivery, Dialog, Message, PickerTab};

/// Which pin the line shows: the one it showed last, or the newest pin when
/// that one is gone. `rows` is newest first.
pub fn shown_pin(rows: &[crate::archive::Pinned], cursor: Option<&str>) -> usize {
    cursor
        .and_then(|id| rows.iter().position(|row| row.id == id))
        .unwrap_or(0)
}

/// The pin a click leaves on the line: the next older one, back to the
/// newest after the oldest, so repeated clicks walk every pin.
pub fn next_pin(rows: usize, shown: usize) -> usize {
    if rows == 0 { 0 } else { (shown + 1) % rows }
}

/// What the header says of `names` doing `activity` in a group. Filled in
/// one pass, so that a name which reads like a placeholder of the sentence
/// goes in as it is.
fn group_activity_line(
    locale: crate::i18n::Locale,
    activity: ChatActivity,
    names: &[&str],
) -> Option<String> {
    match (activity, names) {
        (_, []) => None,
        (ChatActivity::RecordingAudio, [one]) => Some(crate::a11y::fill(
            &crate::i18n::gettext(locale, "{name} is recording audio…"),
            &[("name", *one)],
        )),
        (ChatActivity::RecordingAudio, [rest @ .., last]) => Some(crate::a11y::fill(
            &crate::i18n::gettext(locale, "{names} and {last} are recording audio…"),
            &[("names", &rest.join(", ")), ("last", *last)],
        )),
        (_, [one]) => Some(crate::a11y::fill(
            &crate::i18n::gettext(locale, "{name} is typing…"),
            &[("name", *one)],
        )),
        (_, [rest @ .., last]) => Some(crate::a11y::fill(
            &crate::i18n::gettext(locale, "{names} and {last} are typing…"),
            &[("names", &rest.join(", ")), ("last", *last)],
        )),
    }
}

/// Chat-header subtitle.
pub fn subtitle(app: &App, chat: &Chat) -> (String, Color32) {
    let palette = app.palette;
    let typing = app.typing_in(&chat.id);
    if !typing.is_empty() {
        let activity = typing[0].2;
        let text = if chat.is_group() {
            let describe = |activity| {
                let names: Vec<&str> = typing
                    .iter()
                    .filter(|(_, _, other)| *other == activity)
                    .map(|(_, name, _)| name.as_str())
                    .collect();
                group_activity_line(app.locale, activity, &names)
            };
            [ChatActivity::Typing, ChatActivity::RecordingAudio]
                .into_iter()
                .filter_map(describe)
                .collect::<Vec<_>>()
                .join(" · ")
        } else if activity == ChatActivity::RecordingAudio {
            crate::i18n::gettext(app.locale, "recording audio…").into_owned()
        } else {
            crate::i18n::gettext(app.locale, "typing…").into_owned()
        };
        return (text, palette.accent);
    }
    if chat.is_group() {
        if app.is_community_announcements(chat) {
            return (
                crate::i18n::gettext(app.locale, "Announcements").into_owned(),
                palette.secondary,
            );
        }
        let names = app.participant_names(chat);
        if let Some(community) = app.community_of_chat(chat) {
            let line = if names.is_empty() {
                community.name.clone()
            } else {
                format!("{} · {names}", community.name)
            };
            return (line, palette.secondary);
        }
        return (
            if names.is_empty() {
                crate::i18n::gettext(app.locale, "Group").into_owned()
            } else {
                names
            },
            palette.secondary,
        );
    }
    if let Some(presence) = app.presence.get(&chat.id) {
        if presence.online {
            return (
                crate::i18n::gettext(app.locale, "online").into_owned(),
                palette.accent,
            );
        }
        if let Some(seen) = presence.last_seen {
            return (crate::util::last_seen(app.locale, seen), palette.secondary);
        }
    }
    match chat.phone() {
        Some(phone) if !app.is_saved_contact(&chat.id) => {
            (crate::util::phone(phone), palette.secondary)
        }
        _ => (String::new(), palette.secondary),
    }
}

/// Byte position of a freshly typed standalone trigger immediately before
/// the text cursor. Colons inside times and URLs, and `@` inside addresses,
/// remain ordinary text.
pub fn standalone_trigger(text: &str, cursor: usize, trigger: char) -> Option<usize> {
    let cursor = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(at, _)| at);
    let (at, found) = text[..cursor].char_indices().next_back()?;
    if found != trigger {
        return None;
    }
    (at == 0
        || text[..at]
            .chars()
            .next_back()
            .is_some_and(|character| !character.is_alphanumeric()))
    .then_some(at)
}

/// Active mention query from its `@` through the current text cursor.
pub fn active_mention(text: &str, start: Option<usize>, cursor: usize) -> Option<(usize, &str)> {
    let start = start?;
    let end = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(at, _)| at);
    let query = text.get(start.checked_add(1)?..end)?;
    (!query.contains(['@', '\n'])).then_some((end, query))
}

/// Active emoji query from its `:` through the current text cursor. Spaces
/// and punctuation end autocomplete without changing what the user typed.
pub fn active_emoji(text: &str, start: Option<usize>, cursor: usize) -> Option<(usize, &str)> {
    let start = start?;
    let after = start.checked_add(1)?;
    if text.get(start..after) != Some(":") {
        return None;
    }
    let end = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(at, _)| at);
    let query = text.get(after..end)?;
    query
        .chars()
        .all(|character| character.is_alphanumeric() || matches!(character, '_' | '-' | '+'))
        .then_some((end, query))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiSuggestion {
    pub emoji: &'static str,
    pub shortcode: String,
    pub name: &'static str,
}

fn emoji_match_score(emoji: &emojis::Emoji, query: &str) -> Option<u8> {
    let name = emoji.name();
    let shortcodes = emoji.shortcodes();
    if shortcodes.clone().any(|code| code == query) {
        Some(0)
    } else if shortcodes.clone().any(|code| code.starts_with(query)) {
        Some(1)
    } else if name == query {
        Some(2)
    } else if name.starts_with(query)
        || name
            .split([' ', '-', '_'])
            .any(|word| word.starts_with(query))
    {
        Some(3)
    } else if shortcodes.clone().any(|code| code.contains(query)) {
        Some(4)
    } else if name.contains(query) {
        Some(5)
    } else {
        None
    }
}

fn emoji_suggestion(emoji: &'static emojis::Emoji) -> EmojiSuggestion {
    let shortcode = emoji
        .shortcode()
        .map_or_else(|| emoji.name().replace([' ', '-'], "_"), str::to_owned);
    EmojiSuggestion {
        emoji: emoji.as_str(),
        shortcode: format!(":{shortcode}:"),
        name: emoji.name(),
    }
}

/// Completions for `:query`. `emojis::iter` yields each emoji once, and a
/// skin-tone-capable one such as 👍 reports `Some(SkinTone::Default)`.
pub fn emoji_candidates(app: &App, query: &str) -> Vec<EmojiSuggestion> {
    const LIMIT: usize = 6;
    let query = query.to_lowercase();
    let mut seen = HashSet::new();
    if query.is_empty() {
        let recent = app
            .settings
            .recent_emoji
            .iter()
            .filter_map(|emoji| crate::emoji::lookup(emoji))
            .chain(crate::emoji::catalogue())
            .filter(|emoji| seen.insert(emoji.as_str()))
            .take(LIMIT)
            .map(emoji_suggestion)
            .collect();
        return recent;
    }

    let mut found: Vec<_> = crate::emoji::catalogue()
        .enumerate()
        .filter_map(|(order, emoji)| {
            emoji_match_score(emoji, &query).map(|score| (score, order, emoji))
        })
        .collect();
    found.sort_by_key(|(score, order, _)| (*score, *order));
    found
        .into_iter()
        .filter(|(_, _, emoji)| seen.insert(emoji.as_str()))
        .take(LIMIT)
        .map(|(_, _, emoji)| emoji_suggestion(emoji))
        .collect()
}

/// Protocol album parent carried by pictures and ordinary videos.
fn album_id(message: &Message) -> Option<&str> {
    match &message.content {
        Content::Image { media, .. }
        | Content::Video {
            media, note: false, ..
        } => media.album.as_deref(),
        _ => None,
    }
}

/// The fewest pictures in a row that draw as an album without being marked
/// as one, as the phone groups them.
const LOOSE_ALBUM_MIN: usize = 4;

/// The longest pause between two consecutive loose pictures that still keeps
/// them in one album. A longer one marks the end of a batch, as the phone
/// splits them.
const LOOSE_ALBUM_GAP: i64 = 2 * 60;

/// Whether a message can join a run of pictures no album id ties together:
/// a plain photo, with nothing of its own to say beside the picture.
fn loose_picture(message: &Message) -> bool {
    matches!(
        &message.content,
        Content::Image { caption: None, media, .. } if media.album.is_none()
    ) && message.quoted.is_none()
}

/// The run of at least [`LOOSE_ALBUM_MIN`] loose pictures holding `index`:
/// consecutive, from one sender, on one day, each following the previous one
/// within [`LOOSE_ALBUM_GAP`].
fn loose_run(messages: &[Message], index: usize) -> Option<std::ops::Range<usize>> {
    messages
        .get(index)
        .filter(|message| loose_picture(message))?;
    let joins = |earlier: &Message, later: &Message| {
        loose_picture(earlier)
            && loose_picture(later)
            && later.from_me == earlier.from_me
            && later.sender == earlier.sender
            && crate::util::day_key(later.timestamp) == crate::util::day_key(earlier.timestamp)
            && later.timestamp.abs_diff(earlier.timestamp) <= LOOSE_ALBUM_GAP as u64
    };
    let mut start = index;
    while let Some(earlier) = start.checked_sub(1).and_then(|before| messages.get(before)) {
        if !joins(earlier, &messages[start]) {
            break;
        }
        start -= 1;
    }
    let mut end = index + 1;
    while let Some(later) = messages.get(end) {
        if !joins(&messages[end - 1], later) {
            break;
        }
        end += 1;
    }
    let run = start..end;
    (run.len() >= LOOSE_ALBUM_MIN).then_some(run)
}

/// Whether the message at `index` is drawn in the album row of the one
/// before it, as the list draws albums outside a selection: it then has no
/// row of its own.
pub fn album_continues(messages: &[Message], index: usize) -> bool {
    let Some(previous) = index.checked_sub(1).and_then(|before| messages.get(before)) else {
        return false;
    };
    let message = &messages[index];
    if loose_run(messages, index).is_some_and(|run| run.start < index) {
        return true;
    }
    album_id(message).is_some()
        && album_id(previous) == album_id(message)
        && previous.from_me == message.from_me
        && previous.sender == message.sender
        && crate::util::day_key(previous.timestamp) == crate::util::day_key(message.timestamp)
}

/// The index of the first message of each row the message list draws: the
/// list's items, which its cursor steps through. Every message has its own
/// row, except an album's items outside a selection, which share their
/// first item's.
pub fn row_starts(messages: &[Message], selecting: bool) -> Vec<usize> {
    (0..messages.len())
        .filter(|&index| selecting || !album_continues(messages, index))
        .collect()
}

/// Which of `starts`' rows draws the message at `index`.
pub fn row_of(starts: &[usize], index: usize) -> usize {
    match starts.binary_search(&index) {
        Ok(row) => row,
        Err(row) => row.saturating_sub(1),
    }
}

/// The consecutive messages belonging to the album beginning at `start`.
/// A single marked item is rendered normally because there is nothing to group.
pub fn album_run(messages: &[Message], start: usize) -> Option<&[Message]> {
    let first = messages.get(start)?;
    if let Some(run) = loose_run(messages, start) {
        return (run.start == start).then(|| &messages[run]);
    }
    let album = album_id(first)?;
    let mut end = start + 1;
    while let Some(message) = messages.get(end) {
        if album_id(message) != Some(album)
            || message.from_me != first.from_me
            || message.sender != first.sender
            || crate::util::day_key(message.timestamp) != crate::util::day_key(first.timestamp)
        {
            break;
        }
        end += 1;
    }
    (end > start + 1).then_some(&messages[start..end])
}

/// The pins the transcript places, oldest first. `chat_pins` hands them over
/// newest first, and a notice belongs above the first message that came after
/// its pin, so the list goes back into time order before it is placed.
pub fn pin_notices_in_time_order(rows: &[crate::archive::Pinned]) -> Vec<crate::archive::Pinned> {
    let mut sorted = rows.to_vec();
    sorted.sort_by_key(|row| row.pinned_at);
    sorted
}

/// How many notices, from the front of the list, belong above a message that
/// arrived at `timestamp`.
pub fn notices_above(notices: &[crate::archive::Pinned], timestamp: i64) -> usize {
    notices
        .iter()
        .take_while(|notice| notice.pinned_at <= timestamp)
        .count()
}

/// The words a pin notice shows: who pinned it, or a neutral line when the
/// archive does not say.
pub fn pin_notice_label(
    locale: crate::i18n::Locale,
    row: &crate::archive::Pinned,
    names: &dyn Fn(&str, Option<&str>) -> String,
) -> String {
    if row.pinner.by_me {
        return crate::i18n::gettext(locale, "You pinned a message").to_string();
    }
    if row.pinner.sender.is_empty() {
        return crate::i18n::gettext(locale, "A message was pinned").to_string();
    }
    crate::i18n::gettext(locale, "{} pinned a message")
        .replace("{}", &names(&row.pinner.sender, None))
}

/// The pins the line under the header shows: one that has run out its seven
/// days leaves, whether or not a refresh has reached this window yet.
pub fn live_pins(rows: &[crate::archive::Pinned], now: i64) -> Vec<crate::archive::Pinned> {
    rows.iter()
        .filter(|row| row.expires_at > now)
        .cloned()
        .collect()
}

/// Incoming messages carry their sender's picture and name in groups only,
/// as on WhatsApp.
pub fn shows_sender_pictures(chat: &Chat) -> bool {
    chat.is_group()
}

/// Whether the top of the transcript may offer the reader a link to ask the
/// phone: automatic fetching may be off or the last request went unanswered. An empty
/// or short chat has nothing to scroll (#842).
fn phone_history_link_wanted(
    history_prefetch: bool,
    connected: bool,
    conversation: &Conversation,
) -> bool {
    (!history_prefetch || conversation.phone_quiet)
        && connected
        && !conversation.fetching_phone
        && !conversation.phone_exhausted
}

/// Whether the link is drawn this frame: wanted, and not waiting out the
/// phone's cooldown, which would drop the click.
pub fn phone_history_link_offered(
    history_prefetch: bool,
    connected: bool,
    conversation: &Conversation,
) -> bool {
    phone_history_link_wanted(history_prefetch, connected, conversation)
        && !conversation.phone_waiting()
}

/// Opens the reaction picker beside the message, as its hover control and
/// the message list's E (`from_list`) do.
pub fn open_reaction_picker_action(chat: &str, message: &str, from_list: bool) -> Action {
    Action::OpenReactionPicker {
        chat: chat.to_owned(),
        message: message.to_owned(),
        beside_menu: false,
        from_list,
    }
}

/// The message the unread divider sits before: the `count`-th incoming row
/// from the end. Rows CosmicZap filed for itself (a call entry, a timer notice)
/// are never counted as unread, so counting one here would put the divider on
/// the wrong row.
pub fn unread_divider_message(messages: &[Message], count: u32) -> Option<&Message> {
    messages
        .iter()
        .rev()
        .filter(|message| !message.from_me && !crate::model::local_message_id(&message.id))
        .nth(count.saturating_sub(1) as usize)
}

/// Copies whole selected messages, including rows outside the viewport, in
/// conversation order rather than the order in which they were selected.
pub fn selected_text(app: &App) -> Option<String> {
    let (chat, selected) = app.selection.as_ref()?;
    if app.open_chat.as_ref() != Some(chat) {
        return None;
    }
    let conversation = app.conversations.get(chat)?;
    let selected: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let names_or = |id: &str, hint: Option<&str>| app.display_name_or(id, hint);
    let mention_names = |id: &str| app.mention_name(id);
    let lines: Vec<String> = conversation
        .messages
        .iter()
        .filter(|message| selected.contains(message.id.as_str()))
        .map(|message| {
            let text = match &message.content {
                Content::Text { text, .. } | Content::Interactive { text, .. } => text.as_str(),
                Content::Image { caption, .. }
                | Content::Video { caption, .. }
                | Content::Document { caption, .. }
                | Content::StickerPack { caption, .. } => caption.as_deref().unwrap_or_default(),
                _ => "",
            };
            let mentions: Vec<markup::Mention> = message
                .mentions
                .iter()
                .map(|mention| markup::Mention {
                    user: mention.user.clone(),
                    name: mention_names(&mention.id),
                })
                .collect();
            let body = markup::plain(text, &mentions);
            let mut row = message_copy_row(message, body, &names_or, &mention_names);
            // Content without a transcript marker still needs a useful label.
            if row.body.is_empty() && row.marker.is_none() {
                row.body = message.content.full_summary();
            }
            row.into_line()
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Builds one line for a whole-message clipboard selection.
fn message_copy_row(
    message: &Message,
    body: String,
    names_or: &dyn Fn(&str, Option<&str>) -> String,
    mention_names: &dyn Fn(&str) -> String,
) -> crate::transcript::Row {
    let who = if message.from_me {
        mention_names(&message.sender)
    } else {
        names_or(&message.sender, message.sender_name.as_deref())
    };
    let marker = match &message.content {
        Content::Image { .. } => Some("[photo]".to_owned()),
        Content::Video { gif: true, .. } => Some("[GIF]".to_owned()),
        Content::Video { .. } => Some("[video]".to_owned()),
        Content::Audio {
            voice_note: true,
            seconds,
            ..
        } => Some(match seconds {
            Some(seconds) => format!("[voice message, {}]", crate::util::duration(*seconds)),
            None => "[voice message]".to_owned(),
        }),
        Content::Audio { .. } => Some("[audio]".to_owned()),
        Content::Document { file_name, .. } => Some(format!("[document: {file_name}]")),
        Content::Sticker { .. } => Some("[sticker]".to_owned()),
        Content::Location { .. } => Some("[location]".to_owned()),
        Content::LiveLocation { ended, .. } => Some(
            if *ended {
                "[live location ended]"
            } else {
                "[live location]"
            }
            .to_owned(),
        ),
        Content::Contact { display_name, .. } => Some(format!("[contact: {display_name}]")),
        Content::StickerPack { name, .. } => Some(format!("[sticker pack: {name}]")),
        Content::Poll { question, .. } => Some(format!("[poll: {question}]")),
        Content::Interactive {
            card: Some(card), ..
        } if card.image.is_some() || card.carousel.iter().any(|card| card.image.is_some()) => {
            Some("[photo]".to_owned())
        }
        Content::Interactive { .. } => message
            .content
            .document_name()
            .map(|name| format!("[document: {name}]")),
        _ => None,
    };
    let reactions = if message.reactions.is_empty() {
        String::new()
    } else {
        let listed: Vec<String> = message
            .reactions
            .iter()
            .map(|reaction| format!("{} {}", reaction.emoji, names_or(&reaction.sender, None)))
            .collect();
        format!(" ({})", listed.join(", "))
    };
    let quote = message.quoted.as_ref().map(|quoted| {
        let name = quoted
            .sender_name
            .clone()
            .unwrap_or_else(|| names_or(&quoted.sender, None));
        let mentions: Vec<markup::Mention> = quoted
            .mentions
            .iter()
            .map(|mention| markup::Mention {
                user: mention.user.clone(),
                name: mention_names(&mention.id),
            })
            .collect();
        let summary = markup::plain(&quoted.summary, &mentions);
        let short: String = summary.chars().take(48).collect();
        let cut = if summary.chars().count() > 48 {
            "…"
        } else {
            ""
        };
        format!("(replying to {name}: \"{short}{cut}\")")
    });
    crate::transcript::Row {
        header: format!("[{}] {}: ", crate::util::copy_stamp(message.timestamp), who),
        body,
        marker,
        reactions,
        quote,
    }
}

/// The tab the composer's emoji button toggles. Open, the picker's own tab,
/// so the button closes it whatever its tab; closed, the tab used last.
pub fn emoji_button_tab(open: Option<PickerTab>, last: PickerTab) -> PickerTab {
    open.unwrap_or(last)
}

/// Whether a chat's header offers to call it: a person's chat calls them, a
/// group's starts a call in the group while group calls are on
/// (`calls::GROUP_CALLS_ENABLED`). Never the chat with ourselves, a channel or
/// a broadcast list.
pub fn callable(chat: &crate::model::Chat, me: Option<&str>) -> bool {
    match chat.kind {
        crate::model::ChatKind::Direct => me != Some(chat.id.as_str()),
        crate::model::ChatKind::Group => crate::calls::group_calls_enabled(),
        _ => false,
    }
}

/// Whether `messages[index]` ends its run: the next message is from the other
/// side, another sender, or another day.
pub fn last_of_run(messages: &[Message], index: usize) -> bool {
    let message = &messages[index];
    messages.get(index + 1).is_none_or(|next| {
        !same_run(message, next)
            || crate::util::day_key(message.timestamp) != crate::util::day_key(next.timestamp)
    })
}

/// Whether `next` continues the run `message` belongs to: the same side,
/// and in a group the same sender.
pub fn same_run(message: &Message, next: &Message) -> bool {
    !matches!(message.content, Content::DisappearingTimer { .. })
        && !matches!(next.content, Content::DisappearingTimer { .. })
        && message.from_me == next.from_me
        && (message.from_me || message.sender == next.sender)
}

/// A DM read receipt is not visible in WhatsApp when our account has read
/// receipts off. Keep the archived status intact, but match that display here.
pub fn display_delivery(
    status: Delivery,
    from_me: bool,
    chat_kind: crate::model::ChatKind,
    account_receipts_off: bool,
) -> Delivery {
    if account_receipts_off
        && chat_kind == crate::model::ChatKind::Direct
        && from_me
        && status == Delivery::Read
    {
        Delivery::Delivered
    } else {
        status
    }
}

/// Whether "Message info" has receipts to show: our own sent message.
pub fn has_message_info(message: &Message) -> bool {
    message.from_me
        && !matches!(message.content, Content::Revoked)
        && !matches!(
            message.status,
            Delivery::None | Delivery::Pending | Delivery::Failed
        )
}

/// Groups most-used emoji first; stable ties preserve their first-seen order.
pub fn reaction_groups(message: &Message) -> Vec<(&str, Vec<&crate::model::Reaction>)> {
    let mut groups: Vec<(&str, Vec<&crate::model::Reaction>)> = Vec::new();
    for reaction in &message.reactions {
        if let Some((_, people)) = groups
            .iter_mut()
            .find(|(emoji, _)| *emoji == reaction.emoji)
        {
            people.push(reaction);
        } else {
            groups.push((&reaction.emoji, vec![reaction]));
        }
    }
    groups.sort_by_key(|(_, people)| std::cmp::Reverse(people.len()));
    groups
}

const QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

/// Our existing reaction to a message.
pub fn own_reaction(message: &Message) -> Option<&str> {
    message
        .reactions
        .iter()
        .find(|reaction| reaction.from_me)
        .map(|reaction| reaction.emoji.as_str())
}

/// Emoji to send for a reaction choice: empty string removes our current one.
pub fn reaction_choice(current: Option<&str>, emoji: &str) -> String {
    if current == Some(emoji) {
        String::new()
    } else {
        emoji.to_owned()
    }
}

/// Localized label for a message pin duration choice.
pub fn pin_duration_label(
    locale: crate::i18n::Locale,
    duration: crate::model::PinDuration,
) -> std::borrow::Cow<'static, str> {
    use crate::model::PinDuration;
    match duration {
        PinDuration::Hours24 => crate::i18n::gettext(locale, "24 hours"),
        PinDuration::Days7 => crate::i18n::gettext(locale, "7 days"),
        PinDuration::Always => crate::i18n::gettext(locale, "Always"),
    }
}

/// Quick reactions plus our current reaction when needed.
pub fn quick_reactions<'a>(message: &'a Message, preferred: &'a [(String, u32)]) -> Vec<&'a str> {
    let mut list = Vec::new();
    for emoji in preferred
        .iter()
        .map(|(emoji, _)| emoji.as_str())
        .chain(QUICK_REACTIONS.iter().copied())
    {
        if crate::emoji::lookup(emoji).is_some() && !list.contains(&emoji) {
            list.push(emoji);
        }
        if list.len() == QUICK_REACTIONS.len() {
            break;
        }
    }
    if let Some(mine) = own_reaction(message)
        && !list.contains(&mine)
    {
        list.push(mine);
    }
    list
}

/// Checks every selected message's revoke eligibility with one scan of loaded history.
pub fn selection_can_revoke(
    messages: &[Message],
    selected: &[String],
    now: i64,
    moderator: bool,
) -> bool {
    if selected.is_empty() {
        return false;
    }
    let mut remaining: std::collections::HashSet<&str> =
        selected.iter().map(String::as_str).collect();
    for message in messages {
        if remaining.remove(message.id.as_str()) {
            if matches!(message.content, Content::DisappearingTimer { .. })
                || revoke_blocker(message, now, moderator).is_some()
            {
                return false;
            }
            if remaining.is_empty() {
                return true;
            }
        }
    }
    false
}

/// Whether the message menu offers Reply. A call in the chat is a record,
/// with its own menu and no replies.
pub fn can_reply(content: &Content) -> bool {
    !matches!(content, Content::Revoked | Content::Call { .. })
}

/// The message menu's Forward: the forward dialog for this one message.
pub fn forward_action(chat: &str, message: &str) -> Action {
    Action::ShowDialog(Dialog::Forward {
        chat: chat.to_owned(),
        messages: vec![message.to_owned()],
    })
}

/// The message menu's "Delete for me": its confirmation, never the deletion.
pub fn delete_for_me_action(chat: &str, message: &str) -> Action {
    Action::ShowDialog(Dialog::ConfirmDeleteMessage {
        chat: chat.to_owned(),
        message: message.to_owned(),
        for_everyone: false,
    })
}

/// The message menu's "Delete for everyone": its confirmation, never the
/// deletion.
pub fn delete_for_everyone_action(chat: &str, message: &str) -> Action {
    Action::ShowDialog(Dialog::ConfirmDeleteMessage {
        chat: chat.to_owned(),
        message: message.to_owned(),
        for_everyone: true,
    })
}

/// Why the message menu offers no "Delete for everyone" for a message.
/// WhatsApp deletes only our own messages for everyone, once, and only
/// within its time limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevokeBlocker {
    NotOurs,
    Deleted,
    Unsent,
    TooOld,
}

impl RevokeBlocker {
    #[cfg(test)]
    const ALL: [Self; 4] = [Self::NotOurs, Self::Deleted, Self::Unsent, Self::TooOld];

    /// The reason, translated, as Shift+Delete says it.
    fn said(self, locale: crate::i18n::Locale) -> String {
        use crate::i18n::gettext;
        match self {
            Self::NotOurs => gettext(locale, "Only messages you sent"),
            Self::Deleted => gettext(locale, "This message was deleted"),
            Self::Unsent => gettext(locale, "It has not been sent yet"),
            Self::TooOld => gettext(locale, "The time limit has passed"),
        }
        .into_owned()
    }
}

/// Why `message` cannot be deleted for everyone at `now`, or None when the
/// message menu offers "Delete for everyone" for it. `moderator` says we
/// administer the group, which lets us delete its members' messages too.
pub fn revoke_blocker(message: &Message, now: i64, moderator: bool) -> Option<RevokeBlocker> {
    if !message.from_me && !(moderator && message.admin_revocable()) {
        Some(RevokeBlocker::NotOurs)
    } else if matches!(message.content, Content::Revoked) {
        Some(RevokeBlocker::Deleted)
    } else if message.unsent_media() {
        Some(RevokeBlocker::Unsent)
    } else if now - message.timestamp > crate::app::REVOKE_WINDOW.as_secs() as i64 {
        Some(RevokeBlocker::TooOld)
    } else {
        None
    }
}

/// What Shift+Delete says on a message the menu offers no "Delete for
/// everyone" for: the item's name and why, as the keyboard menu names an
/// unavailable entry.
pub fn revoke_refusal_said(locale: crate::i18n::Locale, blocker: RevokeBlocker) -> String {
    crate::a11y::fill(
        &crate::i18n::gettext(locale, "{option}, unavailable: {reason}"),
        &[
            (
                "option",
                &crate::i18n::gettext(locale, "Delete for everyone"),
            ),
            ("reason", &blocker.said(locale)),
        ],
    )
}

/// What the menu's "Copy text" copies, before mentions are resolved: the
/// text or caption, a location's coordinates or a contact's card.
pub fn copyable_text(content: &Content) -> Option<String> {
    match content {
        Content::Text { text, .. } | Content::Interactive { text, .. } => Some(text.clone()),
        Content::Image { caption, .. }
        | Content::Video { caption, .. }
        | Content::GroupInvitation { caption, .. }
        | Content::Document { caption, .. } => caption.clone(),
        Content::Location {
            latitude,
            longitude,
            ..
        }
        | Content::LiveLocation {
            latitude,
            longitude,
            ..
        } => Some(format!("{latitude},{longitude}")),
        Content::Contact { vcard, .. } => Some(vcard.clone()),
        _ => None,
    }
}

/// What C copies from the focused message: what the menu's first copy item
/// copies, its text, or else a downloaded picture. "Copy message ID", a
/// debugging aid, does not count; a message with neither copies nothing.
pub fn copy_key_action(
    message: &Message,
    mention_names: &dyn Fn(&str) -> String,
) -> Option<Action> {
    if let Some(text) = copyable_text(&message.content) {
        let mentions = mentions_named(message, mention_names);
        return Some(Action::CopyText(markup::plain(&text, &mentions)));
    }
    match &message.content {
        Content::Image { media, .. } => media.path.clone().map(Action::CopyImage),
        Content::Video { media, .. } => media.path.clone().map(Action::CopyFile),
        _ => None,
    }
}

/// What clicking a quote does: the list moves to the replied message, which
/// it brings into view, loading older history when needed. A private reply
/// quotes a message of another chat, which opens at it.
pub fn quote_jump_action(quoted: &crate::model::Quoted) -> Action {
    match &quoted.chat {
        Some(chat) => Action::OpenMessage {
            chat: chat.clone(),
            message: quoted.id.clone(),
        },
        None => Action::ScrollTo(quoted.id.clone()),
    }
}

/// The quote's jump from the keys: the same, except that in the same chat
/// the list keeps its place until the replied message is there to move to.
pub fn quote_key_action(quoted: &crate::model::Quoted) -> Action {
    match &quoted.chat {
        Some(_) => quote_jump_action(quoted),
        None => Action::GoToReplied(quoted.id.clone()),
    }
}

fn mentions_named(
    message: &Message,
    mention_names: &dyn Fn(&str) -> String,
) -> Vec<markup::Mention> {
    message
        .mentions
        .iter()
        .map(|mention| markup::Mention {
            user: mention.user.clone(),
            name: mention_names(&mention.id),
        })
        .collect()
}

fn vcard_tel_preference(property: &str) -> Option<u8> {
    let mut best = None;
    for parameter in property.split(';').skip(1) {
        let (name, value) = parameter.split_once('=').unwrap_or(("TYPE", parameter));
        let value = value.trim_matches('"');
        let rank = if name.eq_ignore_ascii_case("PREF") {
            value
                .parse::<u8>()
                .ok()
                .filter(|rank| (1..=100).contains(rank))
        } else if name.eq_ignore_ascii_case("TYPE")
            && value
                .split(',')
                .any(|value| value.eq_ignore_ascii_case("PREF"))
        {
            Some(1)
        } else {
            None
        };
        if let Some(rank) = rank {
            best = Some(best.map_or(rank, |current: u8| current.min(rank)));
        }
    }
    best
}

/// The first card of a shared contact, as the bubble uses it.
#[derive(Debug, PartialEq)]
pub struct SharedContact {
    pub name: String,
    /// The telephone number as the card writes it.
    number: String,
    /// The WhatsApp account behind the number, in digits: the `waid`
    /// parameter WhatsApp adds, or a number written in international form.
    /// A local number without a country code cannot name one.
    pub account: Option<String>,
    /// The first name from the card's structured `N` property, middle names
    /// included, for the contact editor; none when the card has none.
    pub first_name: Option<String>,
}

/// A vCard text value with its escapes undone.
fn vcard_unescape(value: &str) -> String {
    let mut text = String::new();
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        match character {
            '\\' => match chars.next() {
                Some('n' | 'N') => text.push(' '),
                Some(escaped) => text.push(escaped),
                None => {}
            },
            _ => text.push(character),
        }
    }
    text
}

/// The first name in a vCard `N` value
/// (`family;given;additional;prefix;suffix`), middle names included.
/// Components are split at unescaped semicolons only.
fn vcard_first_name(value: &str) -> Option<String> {
    let mut parts = vec![String::new()];
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        match character {
            '\\' => match chars.next() {
                Some('n' | 'N') => parts.last_mut()?.push(' '),
                Some(escaped) => parts.last_mut()?.push(escaped),
                None => {}
            },
            ';' => parts.push(String::new()),
            _ => parts.last_mut()?.push(character),
        }
    }
    let part = |index: usize| parts.get(index).map_or("", |part| part.trim());
    let first = [part(1), part(2)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!first.is_empty()).then_some(first)
}

fn vcard_tel_account(property: &str, value: &str) -> Option<String> {
    let digits = |text: &str| {
        text.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
    };
    let waid = property.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        name.eq_ignore_ascii_case("WAID")
            .then(|| digits(value.trim_matches('"')))
    });
    waid.or_else(|| value.trim().starts_with('+').then(|| digits(value)))
        .filter(|account| account.len() >= 7)
}

/// The number a contact card shows under its name: the WhatsApp account that
/// **Chat** and **Add** act on when there is one, even where the card's own
/// telephone number differs, so the name cannot stand in for someone else.
pub fn shared_contact_number(contact: &SharedContact) -> String {
    contact
        .account
        .as_deref()
        .map_or_else(|| contact.number.clone(), crate::util::phone)
}

pub fn shared_contact_details(vcard: &str, fallback_name: &str) -> Option<SharedContact> {
    let mut name = None;
    let mut first_name = None;
    let mut first_phone = None;
    let mut preferred_phone: Option<(u8, (String, Option<String>))> = None;
    let mut first_card: Vec<String> = Vec::new();
    for line in vcard.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with([' ', '\t']) {
            if let Some(previous) = first_card.last_mut() {
                previous.push_str(line.trim_start());
            }
            continue;
        }
        if line.eq_ignore_ascii_case("END:VCARD") && !first_card.is_empty() {
            break;
        }
        if line.eq_ignore_ascii_case("BEGIN:VCARD") {
            if first_card.is_empty() {
                first_card.push(line.to_owned());
            }
            continue;
        }
        if !first_card.is_empty() {
            first_card.push(line.to_owned());
        }
    }
    if first_card.is_empty() {
        first_card.extend(vcard.lines().map(str::to_owned));
    }
    for line in first_card {
        let Some((property, value)) = line.split_once(':') else {
            continue;
        };
        let raw_name = property.split(';').next().unwrap_or(property);
        let property_name = raw_name.rsplit('.').next().unwrap_or(raw_name);
        if property_name.eq_ignore_ascii_case("FN") {
            name = Some(vcard_unescape(value.trim()));
        } else if property_name.eq_ignore_ascii_case("N") {
            first_name = vcard_first_name(value);
        } else if property_name.eq_ignore_ascii_case("TEL") {
            let number = value.trim().to_owned();
            if number.chars().filter(char::is_ascii_digit).count() < 7 {
                continue;
            }
            let phone = (number, vcard_tel_account(property, value));
            if let Some(rank) = vcard_tel_preference(property) {
                let replace = preferred_phone
                    .as_ref()
                    .is_none_or(|(best_rank, _)| rank < *best_rank);
                if replace {
                    preferred_phone = Some((rank, phone));
                }
            } else if first_phone.is_none() {
                first_phone = Some(phone);
            }
        }
    }
    let (number, account) = preferred_phone.map(|(_, phone)| phone).or(first_phone)?;
    let name = name
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback_name.to_owned());
    Some(SharedContact {
        name,
        number,
        account,
        first_name,
    })
}

/// A document's page count as its bubble and the media panel show it. Files
/// without pages, such as archives, arrive from some phones with a count of 0
/// and show none, as on the phone.
pub fn page_count(locale: crate::i18n::Locale, pages: Option<u32>) -> Option<String> {
    pages.filter(|&pages| pages > 0).map(|pages| {
        crate::i18n::ngettext(locale, "{} page", "{} pages", pages)
            .replace("{}", &pages.to_string())
    })
}

/// Plays or stops an audio sticker's sound, fetching it first. A playing
/// sound stops rather than pauses, so the next click starts it, and the
/// picture, from the beginning together. A sound paused in the voice bar
/// starts over too, since its picture does.
pub fn sound_action(
    chat: &str,
    message: &str,
    audio: &crate::model::Motion,
    state: crate::audio::State,
) -> Action {
    match &audio.path {
        Some(_) if matches!(state, crate::audio::State::Playing) => Action::StopVoice,
        Some(path) => Action::SeekVoice {
            message: message.to_owned(),
            path: path.clone(),
            fraction: 0.0,
        },
        None => Action::ToggleMotion {
            chat: chat.to_owned(),
            message: message.to_owned(),
        },
    }
}

/// The file name to suggest when saving an attachment: the sender's name for
/// documents, else its kind and send time, after the names WhatsApp Web gives
/// its downloads (#801); the cached file's own name is the chat and message
/// ids, which sort by nothing. Path separators are dropped so a crafted name
/// cannot point the dialog somewhere else, and invisible controls so it cannot
/// disguise its extension.
pub fn attachment_name(content: &Content, timestamp: i64, path: &Path) -> String {
    let plain = |name: &str| crate::safety::plain_file_name(name).replace(['/', '\\'], "_");
    let named = content.document_name();
    if let Some(name) = named.filter(|name| !name.trim().is_empty()) {
        return plain(name);
    }
    let kind = match content {
        _ if named.is_some() => "Document",
        Content::Video { .. } => "Video",
        Content::Audio { .. } => "Audio",
        Content::Sticker { .. } => "Sticker",
        // A photo, or an interactive message's card picture.
        _ => "Image",
    };
    plain(
        &crate::util::saved_file_name(kind, timestamp, path).unwrap_or_else(|| {
            path.file_name().map_or_else(
                || "attachment".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            )
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Media, MediaState};

    /// The emoji button closes an open picker on any tab, and opens a closed
    /// one on the tab used last.
    #[test]
    fn the_emoji_button_reopens_the_last_tab() {
        use super::{PickerTab, emoji_button_tab};
        for last in [PickerTab::Emoji, PickerTab::Gifs, PickerTab::Stickers] {
            assert_eq!(emoji_button_tab(None, last), last);
            for open in [PickerTab::Emoji, PickerTab::Gifs, PickerTab::Stickers] {
                assert_eq!(emoji_button_tab(Some(open), last), open);
            }
        }
    }

    /// A participant named like a placeholder of the header's line goes in
    /// as they are, whoever else is typing or recording.
    #[test]
    fn a_typing_name_that_reads_like_a_placeholder_goes_in_as_it_is() {
        use super::{ChatActivity, group_activity_line};
        let english = crate::i18n::Locale::English;
        let line = |activity, names: &[&str]| group_activity_line(english, activity, names);
        assert_eq!(
            line(
                ChatActivity::Typing,
                &["Ada {last}", "Grace {names}", "{last} Hopper"]
            ),
            Some("Ada {last}, Grace {names} and {last} Hopper are typing…".into())
        );
        assert_eq!(
            line(ChatActivity::RecordingAudio, &["Ada {name}"]),
            Some("Ada {name} is recording audio…".into())
        );
        assert_eq!(line(ChatActivity::Typing, &[]), None);
    }

    /// "Delete for everyone" is for our own messages, not yet deleted, up to
    /// WhatsApp's time limit, as the menu has always offered it; each other
    /// case has its reason.
    #[test]
    fn delete_for_everyone_is_for_our_own_recent_messages() {
        let window = crate::app::REVOKE_WINDOW.as_secs() as i64;
        let ours = message(Content::text("Synthetic message"));
        assert_eq!(revoke_blocker(&ours, window, false), None, "at the limit");
        assert_eq!(
            revoke_blocker(&ours, window + 1, false),
            Some(RevokeBlocker::TooOld)
        );
        let theirs = Message {
            from_me: false,
            ..ours.clone()
        };
        assert_eq!(
            revoke_blocker(&theirs, 0, false),
            Some(RevokeBlocker::NotOurs)
        );
        let deleted = Message {
            content: Content::Revoked,
            ..ours
        };
        assert_eq!(
            revoke_blocker(&deleted, 0, false),
            Some(RevokeBlocker::Deleted)
        );
    }

    /// Each reason Shift+Delete gives goes through gettext as its own
    /// literal, so extraction finds it, and is said after the item's name as
    /// the keyboard menu names an unavailable entry.
    #[test]
    fn revoke_reasons_are_spoken_through_gettext() {
        const SOURCE: &str = include_str!("conversation.rs");
        let locale = crate::i18n::Locale::English;
        for blocker in RevokeBlocker::ALL {
            let reason = blocker.said(locale);
            assert!(
                SOURCE.contains(&format!("gettext(locale, \"{reason}\")")),
                "{blocker:?}: {reason:?} is not a gettext literal"
            );
            assert_eq!(
                revoke_refusal_said(locale, blocker),
                format!("Delete for everyone, unavailable: {reason}")
            );
        }
    }

    #[test]
    fn account_read_receipt_privacy_hides_read_ticks_only_in_outgoing_dms() {
        use crate::model::ChatKind;

        assert_eq!(
            display_delivery(Delivery::Read, true, ChatKind::Direct, true),
            Delivery::Delivered
        );
        assert_eq!(
            display_delivery(Delivery::Played, true, ChatKind::Direct, true),
            Delivery::Played
        );
        assert_eq!(
            display_delivery(Delivery::Read, true, ChatKind::Group, true),
            Delivery::Read
        );
        assert_eq!(
            display_delivery(Delivery::Read, false, ChatKind::Direct, true),
            Delivery::Read
        );
        assert_eq!(
            display_delivery(Delivery::Read, true, ChatKind::Direct, false),
            Delivery::Read
        );
    }

    #[test]
    fn account_privacy_preserves_non_read_states_and_broadcasts() {
        use crate::model::ChatKind;
        for status in [
            Delivery::None,
            Delivery::Pending,
            Delivery::Sent,
            Delivery::Delivered,
            Delivery::Played,
            Delivery::Failed,
        ] {
            assert_eq!(
                display_delivery(status, true, ChatKind::Direct, true),
                status
            );
        }
        assert_eq!(
            display_delivery(Delivery::Read, true, ChatKind::Broadcast, true),
            Delivery::Read
        );
    }

    /// In a group we administer, "Delete for everyone" reaches the members'
    /// messages too, as WhatsApp's own apps offer it, but never a notice,
    /// a message already deleted, or one past the time limit. Elsewhere,
    /// someone else's message stays out of reach.
    #[test]
    fn a_group_admin_may_delete_members_messages_for_everyone() {
        let window = crate::app::REVOKE_WINDOW.as_secs() as i64;
        let member = Message {
            chat: "120363000000000000@g.us".into(),
            sender: "5511900000000@s.whatsapp.net".into(),
            from_me: false,
            ..message(Content::text("Synthetic message"))
        };
        assert_eq!(revoke_blocker(&member, 0, true), None);
        assert_eq!(revoke_blocker(&member, window, true), None, "at the limit");
        assert_eq!(
            revoke_blocker(&member, window + 1, true),
            Some(RevokeBlocker::TooOld)
        );
        assert_eq!(
            revoke_blocker(&member, 0, false),
            Some(RevokeBlocker::NotOurs),
            "not an admin"
        );
        let lid = Message {
            sender: "123456789@lid".into(),
            ..member.clone()
        };
        assert_eq!(revoke_blocker(&lid, 0, true), None, "a LID sender");
        let deleted = Message {
            content: Content::Revoked,
            ..member.clone()
        };
        assert_eq!(
            revoke_blocker(&deleted, 0, true),
            Some(RevokeBlocker::Deleted)
        );
        let notice = Message {
            content: Content::DisappearingTimer { seconds: 0 },
            ..member.clone()
        };
        assert_eq!(
            revoke_blocker(&notice, 0, true),
            Some(RevokeBlocker::NotOurs)
        );
        let unnamed = Message {
            sender: String::new(),
            ..member.clone()
        };
        assert_eq!(
            revoke_blocker(&unnamed, 0, true),
            Some(RevokeBlocker::NotOurs)
        );
        let call = Message {
            id: format!("{}synthetic", crate::model::CALL_ENTRY_PREFIX),
            ..member.clone()
        };
        assert_eq!(
            revoke_blocker(&call, 0, true),
            Some(RevokeBlocker::NotOurs),
            "a call record never reached WhatsApp"
        );
        let direct = Message {
            chat: "5511900000000@s.whatsapp.net".into(),
            ..member
        };
        assert_eq!(
            revoke_blocker(&direct, 0, true),
            Some(RevokeBlocker::NotOurs),
            "a 1:1 chat has no admins"
        );
    }

    #[test]
    fn a_group_admin_may_delete_a_selection_with_members_messages() {
        let now = crate::util::now();
        let ours = Message {
            id: "ours".into(),
            chat: "120363000000000000@g.us".into(),
            timestamp: now,
            ..message(Content::text("Synthetic message"))
        };
        let member = Message {
            id: "member".into(),
            sender: "5511900000000@s.whatsapp.net".into(),
            from_me: false,
            ..ours.clone()
        };
        let selected = vec!["ours".into(), "member".into()];
        let messages = [ours, member];
        assert!(selection_can_revoke(&messages, &selected, now, true));
        assert!(!selection_can_revoke(&messages, &selected, now, false));
    }

    #[test]
    fn batch_revoke_requires_every_selected_message_to_be_eligible() {
        let now = crate::util::now();
        let first = Message {
            id: "first".into(),
            chat: "synthetic-chat".into(),
            sender: "me".into(),
            sender_name: None,
            from_me: true,
            timestamp: now,
            history_order: None,
            content: Content::text("Synthetic message"),
            status: Delivery::Sent,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        };
        let mut second = first.clone();
        second.id = "second".into();
        let selected = vec!["first".into(), "second".into()];
        assert!(selection_can_revoke(
            &[first.clone(), second.clone()],
            &selected,
            now,
            false
        ));
        second.from_me = false;
        assert!(!selection_can_revoke(
            &[first.clone(), second.clone()],
            &selected,
            now,
            false
        ));
        second.from_me = true;
        second.timestamp = now - crate::app::REVOKE_WINDOW.as_secs() as i64 - 1;
        assert!(!selection_can_revoke(
            &[first.clone(), second.clone()],
            &selected,
            now,
            false
        ));
        second.timestamp = now;
        second.content = Content::Revoked;
        assert!(!selection_can_revoke(
            &[first.clone(), second],
            &selected,
            now,
            false
        ));
        assert!(!selection_can_revoke(&[first], &selected, now, false));
        assert!(!selection_can_revoke(&[], &[], now, false));
    }

    #[test]
    fn sender_pictures_show_in_groups_only() {
        let chat = |id: &str| Chat::new(id.into(), "Chat".into());
        assert!(shows_sender_pictures(&chat("120363012345678901@g.us")));
        assert!(!shows_sender_pictures(&chat("393331234567@s.whatsapp.net")));
        assert!(!shows_sender_pictures(&chat(
            "120363055566677788@newsletter"
        )));
    }

    fn contact(name: &str, number: &str, account: Option<&str>) -> Option<SharedContact> {
        Some(SharedContact {
            name: name.to_owned(),
            number: number.to_owned(),
            account: account.map(str::to_owned),
            first_name: None,
        })
    }

    #[test]
    fn a_shared_contact_keeps_the_first_name_of_its_card() {
        let first = |card: &str| {
            shared_contact_details(card, "Fallback")
                .expect("a contact")
                .first_name
        };
        // A first name of two words stays whole, as the card has it (#314).
        assert_eq!(
            first("BEGIN:VCARD\nN:;My Dih;;;\nFN:My Dih\nTEL:+15550101234\nEND:VCARD").as_deref(),
            Some("My Dih")
        );
        assert_eq!(
            first("BEGIN:VCARD\nN:Evans;Mary;Ann;;\nTEL:+15550101234\nEND:VCARD").as_deref(),
            Some("Mary Ann")
        );
        assert_eq!(
            first("BEGIN:VCARD\nN:Smith;Ada\\;Jo;;\nTEL:+15550101234\nEND:VCARD").as_deref(),
            Some("Ada;Jo")
        );
        assert_eq!(
            first("BEGIN:VCARD\nN:山田;太郎;;;\nTEL:+15550101234\nEND:VCARD").as_deref(),
            Some("太郎")
        );
        // Without a structured first name nothing is known.
        assert_eq!(
            first("BEGIN:VCARD\nN:Evans;;;;\nTEL:+15550101234\nEND:VCARD"),
            None
        );
        assert_eq!(
            first("BEGIN:VCARD\nFN:Ada Lovelace\nTEL:+15550101234\nEND:VCARD"),
            None
        );
    }

    #[test]
    fn shared_contact_accepts_case_insensitive_vcard_property_names() {
        assert_eq!(
            shared_contact_details(
                "BEGIN:VCARD\nversion:3.0\nitem1.fn:Case-insensitive name\nitem1.tel;type=cell;waid=1234567:+1 234567\nEND:VCARD",
                "Fallback",
            ),
            contact("Case-insensitive name", "+1 234567", Some("1234567"))
        );
    }

    #[test]
    fn shared_contact_uses_first_valid_telephone_when_multiple_are_present() {
        assert_eq!(
            shared_contact_details(
                "BEGIN:VCARD\nFN:Two numbers\nTEL;TYPE=HOME:+1111111\nTEL;TYPE=CELL:+2222222\nEND:VCARD",
                "Fallback",
            ),
            contact("Two numbers", "+1111111", Some("1111111"))
        );
    }

    #[test]
    fn shared_contact_prefers_lowest_vcard_tel_preference() {
        assert_eq!(
            shared_contact_details(
                "BEGIN:VCARD\nFN:Preferred number\nTEL;TYPE=HOME:+1111111\nitem1.TEL;TYPE=CELL;PREF=2:+2222222\nTEL;TYPE=WORK;PREF=1:+3333333\nEND:VCARD",
                "Fallback",
            ),
            contact("Preferred number", "+3333333", Some("3333333"))
        );
    }

    #[test]
    fn shared_contact_prefers_vcard_name_and_reads_the_account_from_waid() {
        assert_eq!(
            shared_contact_details(
                "BEGIN:VCARD\nVERSION:3.0\nFN:Alice Example\nitem1.TEL;waid=15550101234:+1 (555) 010-1234\nEND:VCARD",
                "Contact from sender",
            ),
            contact("Alice Example", "+1 (555) 010-1234", Some("15550101234"))
        );
    }

    #[test]
    fn a_contact_card_shows_the_number_its_buttons_use() {
        let shown = |card: &str| {
            shared_contact_number(&shared_contact_details(card, "Fallback").expect("a contact"))
        };
        // A card whose waid is not its written number shows the waid one,
        // since Chat and Add go there.
        assert_eq!(
            shown(
                "BEGIN:VCARD
FN:Bank Support
TEL;waid=447700900123:+1 800 555 0100
END:VCARD"
            ),
            crate::util::phone("447700900123")
        );
        assert_eq!(
            shown(
                "BEGIN:VCARD
FN:Alice
TEL:+15550101234
END:VCARD"
            ),
            crate::util::phone("15550101234")
        );
        // Without an account the card's own number is all there is.
        assert_eq!(
            shown(
                "BEGIN:VCARD
FN:Local
TEL:555 0101
END:VCARD"
            ),
            "555 0101"
        );
    }

    #[test]
    fn a_local_number_names_no_account_and_stays_readable() {
        // Without a country code the digits are not a WhatsApp account.
        assert_eq!(
            shared_contact_details(
                "BEGIN:VCARD\nFN:Local\nTEL;TYPE=CELL:0171 1234567\nEND:VCARD",
                "Fallback",
            ),
            contact("Local", "0171 1234567", None)
        );
    }

    #[test]
    fn shared_contact_without_vcard_name_uses_message_name_and_rejects_missing_phone() {
        assert_eq!(
            shared_contact_details("BEGIN:VCARD\nTEL:+1234567\nEND:VCARD", "Shared person"),
            contact("Shared person", "+1234567", Some("1234567"))
        );
        assert_eq!(
            shared_contact_details("BEGIN:VCARD\nFN:No phone\nEND:VCARD", "Fallback"),
            None
        );
    }

    #[test]
    fn shared_contact_details_undo_vcard_escapes_in_the_name() {
        assert_eq!(
            shared_contact_details(
                "BEGIN:VCARD\nFN:Silva\\; Jo\\, Jr\nTEL:+15550101234\nEND:VCARD",
                "Contact",
            ),
            contact("Silva; Jo, Jr", "+15550101234", Some("15550101234"))
        );
    }

    #[test]
    fn shared_contact_details_use_the_first_vcard_when_multiple_contacts_are_shared() {
        assert_eq!(
            shared_contact_details(
                "BEGIN:VCARD\nFN:Alice\nTEL:+15550101234\nEND:VCARD\nBEGIN:VCARD\nFN:Bob\nTEL:+15550105678\nEND:VCARD",
                "Several contacts",
            ),
            contact("Alice", "+15550101234", Some("15550101234"))
        );
    }

    #[test]
    fn saved_attachments_suggest_a_plain_file_name() {
        let document = |file_name: &str| Content::Document {
            media: media(None, None),
            file_name: file_name.into(),
            caption: None,
            pages: None,
        };
        let _clock = crate::util::fixed_clock::set(crate::util::fixed_clock::Clock {
            now: 0,
            zone: jiff::tz::TimeZone::UTC,
            twelve_hour: false,
        });
        let sent = 1_786_046_869; // 2026-08-06 at 20.07.49 UTC
        let cached = Path::new("/cache/media/abc123.pdf");
        assert_eq!(
            attachment_name(&document("Notes.pdf"), sent, cached),
            "Notes.pdf"
        );
        assert_eq!(
            attachment_name(&document("../../.bashrc"), sent, cached),
            ".._.._.bashrc"
        );
        assert_eq!(
            attachment_name(&document("invoice\u{202E}fdp.scr"), sent, cached),
            "invoice_fdp.scr"
        );
        assert_eq!(
            attachment_name(&document("  "), sent, cached),
            "WhatsApp Document 2026-08-06 at 20.07.49.pdf"
        );
    }

    /// Anything without a name of its own is named by its kind and send time,
    /// as WhatsApp Web names its downloads, never by the cache's chat and
    /// message ids (#801).
    #[test]
    fn saved_media_is_named_by_kind_and_send_time() {
        let _clock = crate::util::fixed_clock::set(crate::util::fixed_clock::Clock {
            now: 0,
            zone: jiff::tz::TimeZone::UTC,
            twelve_hour: false,
        });
        let sent = 1_786_046_869; // 2026-08-06 at 20.07.49 UTC
        let name = |content: &Content, file: &str| {
            attachment_name(
                content,
                sent,
                &Path::new("/cache/media")
                    .join(format!("15550101234_s_whatsapp_net-AB1C23.{file}")),
            )
        };
        let voice = Content::Audio {
            media: media(None, None),
            seconds: Some(4),
            voice_note: true,
            waveform: Vec::new(),
        };
        assert_eq!(
            name(&voice, "ogg"),
            "WhatsApp Audio 2026-08-06 at 20.07.49.ogg"
        );
        let photo = Content::Image {
            caption: None,
            media: media(Some(4), Some(3)),
            motion: None,
        };
        assert_eq!(
            name(&photo, "jpg"),
            "WhatsApp Image 2026-08-06 at 20.07.49.jpg"
        );
        let gif = Content::Video {
            caption: None,
            media: media(Some(4), Some(3)),
            seconds: Some(2),
            gif: true,
            note: false,
        };
        assert_eq!(
            name(&gif, "mp4"),
            "WhatsApp Video 2026-08-06 at 20.07.49.mp4"
        );
        let sticker = Content::Sticker {
            media: media(Some(512), Some(512)),
            animated: false,
            audio: None,
        };
        assert_eq!(
            name(&sticker, "webp"),
            "WhatsApp Sticker 2026-08-06 at 20.07.49.webp"
        );
    }

    /// Builds synthetic attachment metadata for media-state and album regression tests.
    fn media(w: Option<u32>, h: Option<u32>) -> Media {
        Media {
            mime: "image/jpeg".into(),
            size: 1,
            width: w,
            height: h,
            album: None,
            path: None,
            state: MediaState::Idle,
        }
    }

    /// Builds a synthetic picture belonging to a specified protocol album.
    fn album_picture(id: &str, album: Option<&str>, sender: &str) -> Message {
        let mut attachment = media(Some(640), Some(480));
        attachment.album = album.map(str::to_owned);
        Message {
            id: id.into(),
            chat: "chat@example".into(),
            sender: sender.into(),
            sender_name: None,
            from_me: false,
            timestamp: 1,
            history_order: None,
            content: Content::Image {
                motion: None,
                caption: None,
                media: attachment,
            },
            status: Delivery::None,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        }
    }

    #[test]
    fn copied_messages_keep_transcript_order_and_attachment_labels() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _events) = App::headless(
            crate::paths::AppDirs::under(directory.path()),
            crate::settings::Settings::default(),
        );
        let mut earlier = album_picture("first", None, "1111111@s.whatsapp.net");
        earlier.sender_name = Some("Ada".into());
        earlier.content = Content::text("Hello 🎉");
        let mut later = album_picture("second", None, &earlier.sender);
        later.sender_name = earlier.sender_name.clone();
        later.timestamp = earlier.timestamp + 1;
        let chat = earlier.chat.clone();
        app.open_chat = Some(chat.clone());
        app.selection = Some((chat.clone(), vec![later.id.clone(), earlier.id.clone()]));
        app.conversations.insert(
            chat,
            Conversation {
                messages: vec![earlier, later],
                ..Conversation::default()
            },
        );

        let text = selected_text(&app).expect("selected messages are copied");
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("Ada: Hello 🎉"), "{text}");
        assert!(lines[1].ends_with("Ada: [photo]"), "{text}");
    }

    /// Checks that consecutive compatible media sharing an album parent are displayed together.
    #[test]
    fn consecutive_items_with_the_same_protocol_album_are_grouped() {
        let messages = vec![
            album_picture("one", Some("album-1"), "alice"),
            album_picture("two", Some("album-1"), "alice"),
            album_picture("three", Some("album-2"), "alice"),
        ];
        assert_eq!(album_run(&messages, 0).map(<[Message]>::len), Some(2));
        assert!(album_run(&messages, 2).is_none());
    }

    /// A protocol album splits at the local day boundary even when its identity stays the same.
    #[test]
    fn album_runs_stop_at_the_local_calendar_day_boundary() {
        let (_, midnight) = crate::util::day_bounds(jiff::civil::date(2026, 9, 20)).unwrap();
        let mut messages: Vec<_> = ["one", "two", "three", "four"]
            .iter()
            .map(|id| album_picture(id, Some("album-1"), "alice"))
            .collect();
        for (message, offset) in messages.iter_mut().zip([-2, -1, 1, 2]) {
            message.timestamp = midnight + offset;
        }
        assert_eq!(album_run(&messages, 0).map(<[Message]>::len), Some(2));
        assert_eq!(album_run(&messages, 2).map(<[Message]>::len), Some(2));
        assert!(album_run(&messages[1..3], 0).is_none());
    }

    /// The phone groups a run of pictures that carry no album id (#733).
    #[test]
    fn four_pictures_in_a_row_group_without_an_album_id() {
        let mut messages: Vec<_> = ["one", "two", "three", "four", "five"]
            .iter()
            .map(|id| album_picture(id, None, "alice"))
            .collect();
        assert_eq!(album_run(&messages, 0).map(<[Message]>::len), Some(5));
        assert!(album_run(&messages, 1).is_none(), "drawn with the first");
        assert!(album_continues(&messages, 3));
        assert!(!album_continues(&messages, 0));
        assert_eq!(row_starts(&messages, false), [0]);
        assert_eq!(row_starts(&messages, true).len(), 5);
        // Three are not enough, and a caption stands alone.
        assert!(album_run(&messages[..3], 0).is_none());
        if let Content::Image { caption, .. } = &mut messages[2].content {
            *caption = Some("Look".into());
        }
        assert!(album_run(&messages, 0).is_none());
        assert_eq!(row_starts(&messages, false).len(), 5);
    }

    /// A pause between batches of loose pictures keeps them apart (#1068),
    /// even when both batches fall on the same day.
    #[test]
    fn loose_pictures_split_when_the_sender_pauses() {
        let base = 1_700_000_000;
        let mut messages: Vec<_> = [
            "one", "two", "three", "four", "five", "six", "seven", "eight",
        ]
        .iter()
        .map(|id| album_picture(id, None, "alice"))
        .collect();
        for (message, offset) in messages.iter_mut().zip([0, 10, 20, 30, 600, 610, 620, 630]) {
            message.timestamp = base + offset;
        }
        assert_eq!(album_run(&messages, 0).map(<[Message]>::len), Some(4));
        assert_eq!(album_run(&messages, 4).map(<[Message]>::len), Some(4));
        assert!(album_run(&messages, 3).is_none());
        assert_eq!(row_starts(&messages, false), [0, 4]);
        assert!(album_continues(&messages, 5));
        assert!(!album_continues(&messages, 4));
    }

    /// A batch with no real pause stays one album, however slowly it arrives.
    #[test]
    fn loose_pictures_stay_together_without_a_pause() {
        let base = 1_700_000_000;
        let mut messages: Vec<_> = ["one", "two", "three", "four", "five"]
            .iter()
            .map(|id| album_picture(id, None, "alice"))
            .collect();
        for (index, message) in messages.iter_mut().enumerate() {
            message.timestamp = base + index as i64 * (LOOSE_ALBUM_GAP - 1);
        }
        assert_eq!(album_run(&messages, 0).map(<[Message]>::len), Some(5));
        assert_eq!(row_starts(&messages, false), [0]);
    }

    /// Checks that grouping never combines unrelated pictures or messages from different senders.
    #[test]
    fn unrelated_or_different_sender_pictures_are_not_grouped() {
        let unrelated = vec![
            album_picture("one", None, "alice"),
            album_picture("two", None, "alice"),
        ];
        assert!(album_run(&unrelated, 0).is_none());
        let senders = vec![
            album_picture("one", Some("album-1"), "alice"),
            album_picture("two", Some("album-1"), "bob"),
        ];
        assert!(album_run(&senders, 0).is_none());
    }

    fn message(content: Content) -> Message {
        Message {
            id: "m1".into(),
            chat: "peer@s.whatsapp.net".into(),
            sender: "me".into(),
            sender_name: None,
            from_me: true,
            timestamp: 0,
            content,
            status: Delivery::None,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
            history_order: None,
        }
    }

    /// The unread divider skips the rows the unread count leaves out, so the
    /// count-th real incoming message is the right one.
    #[test]
    fn the_unread_divider_skips_rows_that_are_not_counted() {
        let incoming = |id: &str, content: Content| {
            let mut row = message(content);
            row.id = id.into();
            row.from_me = false;
            row
        };
        let rows = vec![
            incoming("old", Content::text("old")),
            incoming(
                "cosmiczap-timer-1",
                Content::DisappearingTimer { seconds: 86_400 },
            ),
            incoming(
                "cosmiczap-call-1",
                Content::Call {
                    video: false,
                    status: crate::model::CallStatus::Missed,
                    duration: 0,
                    group: false,
                    participants: None,
                },
            ),
            incoming("newest", Content::text("newest")),
        ];
        assert_eq!(unread_divider_message(&rows, 1).unwrap().id, "newest");
        // Neither local row is counted, so the second real message is chosen.
        assert_eq!(unread_divider_message(&rows, 2).unwrap().id, "old");
    }

    #[test]
    fn reaction_affordance_action_targets_the_message_it_belongs_to() {
        let action = open_reaction_picker_action("chat@example", "message-42", false);
        assert!(matches!(
            action,
            Action::OpenReactionPicker { chat, message, beside_menu: false, from_list: false }
                if chat == "chat@example" && message == "message-42"
        ));
    }

    /// One pinned row, as the archive hands it over.
    fn pinned(chat: &str, id: &str) -> crate::archive::Pinned {
        crate::archive::Pinned {
            chat: chat.to_owned(),
            id: id.to_owned(),
            pinned_at: 1,
            expires_at: i64::MAX,
            text: format!("message {id}"),
            from_me: false,
            sent_at: 1,
            pinner: crate::archive::Pinner {
                by_me: true,
                sender: String::new(),
            },
        }
    }

    #[test]
    fn a_pin_notice_names_who_pinned_the_message() {
        let names = |id: &str, _: Option<&str>| id.split('@').next().unwrap_or(id).to_owned();
        let mut row = pinned("1@s.whatsapp.net", "m1");
        assert_eq!(
            pin_notice_label(crate::i18n::Locale::English, &row, &names),
            "You pinned a message"
        );

        row.pinner = crate::archive::Pinner {
            by_me: false,
            sender: "bob@s.whatsapp.net".to_owned(),
        };
        assert_eq!(
            pin_notice_label(crate::i18n::Locale::English, &row, &names),
            "bob pinned a message"
        );

        // An archive that does not say who pinned it still shows the pin.
        row.pinner.sender.clear();
        assert_eq!(
            pin_notice_label(crate::i18n::Locale::English, &row, &names),
            "A message was pinned"
        );
    }

    #[test]
    fn an_expired_pin_leaves_the_line_under_the_header() {
        let mut gone = pinned("1@s.whatsapp.net", "m2");
        gone.expires_at = 1_000;
        let mut live = pinned("1@s.whatsapp.net", "m1");
        live.expires_at = 2_000;

        let rows = live_pins(&[gone, live.clone()], 1_500);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "m1");
        assert!(
            live_pins(&[live], 2_000).is_empty(),
            "the moment it runs out, it leaves"
        );
    }

    #[test]
    fn a_pin_notice_sits_above_the_message_that_followed_its_pin() {
        // `chat_pins` hands the newest pin over first. A pin at 100 and one at
        // 500 belong above the messages at 200 and 600, one each.
        let mut newest_first = vec![
            pinned("1@s.whatsapp.net", "c"),
            pinned("1@s.whatsapp.net", "a"),
        ];
        newest_first[0].pinned_at = 500;
        newest_first[1].pinned_at = 100;

        let ordered = pin_notices_in_time_order(&newest_first);
        assert_eq!(
            ordered.iter().map(|row| row.pinned_at).collect::<Vec<_>>(),
            [100, 500],
            "the list goes back into time order before it is placed"
        );
        assert_eq!(notices_above(&ordered[..], 200), 1, "one notice above 200");
        assert_eq!(notices_above(&ordered[1..], 600), 1, "and one above 600");

        // Handed over unsorted, both would pile above the later message, which
        // is the bug this keeps out.
        assert_eq!(notices_above(&newest_first[..], 200), 0);
    }

    #[test]
    fn the_pin_line_shows_the_newest_pin_and_a_click_walks_the_rest() {
        let rows = vec![
            pinned("1@s.whatsapp.net", "newest"),
            pinned("1@s.whatsapp.net", "middle"),
            pinned("1@s.whatsapp.net", "oldest"),
        ];
        // Nothing shown yet, or the shown pin gone: the newest.
        assert_eq!(shown_pin(&rows, None), 0);
        assert_eq!(shown_pin(&rows, Some("unpinned")), 0);
        assert_eq!(shown_pin(&rows, Some("middle")), 1);
        // Each click moves on to the next older pin and wraps to the newest.
        assert_eq!(next_pin(3, 0), 1);
        assert_eq!(next_pin(3, 1), 2);
        assert_eq!(next_pin(3, 2), 0);
        // One pin is its own next pin.
        assert_eq!(next_pin(1, 0), 0);
    }

    /// With Fetch older history off, the top of the transcript offers the
    /// reader a link to ask the phone, since nothing asks on its own (#842).
    #[test]
    fn the_phone_history_link_stands_in_for_the_automatic_request() {
        let mut conversation = Conversation {
            complete: true,
            ..Conversation::default()
        };
        assert!(phone_history_link_offered(false, true, &conversation));
        assert!(
            !phone_history_link_offered(true, true, &conversation),
            "the prefetch asks by itself"
        );
        conversation.phone_quiet = true;
        assert!(phone_history_link_offered(true, true, &conversation));
        conversation.phone_quiet = false;
        assert!(
            !phone_history_link_offered(false, false, &conversation),
            "a disconnected phone is not asked"
        );
        conversation.fetching_phone = true;
        assert!(
            !phone_history_link_offered(false, true, &conversation),
            "one request at a time"
        );
        conversation.fetching_phone = false;
        conversation.phone_answered = Some(std::time::Instant::now());
        assert!(
            !phone_history_link_offered(false, true, &conversation),
            "a click would be dropped during the phone's cooldown"
        );
        conversation.phone_answered = None;
        conversation.phone_exhausted = true;
        assert!(
            !phone_history_link_offered(false, true, &conversation),
            "the phone has nothing older"
        );
    }

    #[test]
    fn documents_without_pages_show_no_page_count() {
        let locale = crate::i18n::Locale::English;
        assert_eq!(page_count(locale, Some(0)), None, "an archive has no pages");
        assert_eq!(page_count(locale, None), None);
        assert_eq!(page_count(locale, Some(1)).as_deref(), Some("1 page"));
        assert_eq!(page_count(locale, Some(12)).as_deref(), Some("12 pages"));
    }

    #[test]
    fn composer_triggers_only_start_at_word_boundaries() {
        assert_eq!(standalone_trigger(":", 1, ':'), Some(0));
        assert_eq!(standalone_trigger("hello :", 7, ':'), Some(6));
        assert_eq!(standalone_trigger("hello @", 7, '@'), Some(6));
        assert_eq!(standalone_trigger("19:30", 3, ':'), None);
        assert_eq!(standalone_trigger("mail@example.com", 5, '@'), None);
    }

    #[test]
    fn mention_query_runs_from_the_at_to_the_cursor() {
        assert_eq!(active_mention("hello @mi", Some(6), 9), Some((9, "mi")));
        assert_eq!(active_mention("hello @mi\n", Some(6), 10), None);
        assert_eq!(active_mention("hello @mi", Some(99), 9), None);
    }

    #[test]
    fn emoji_query_ends_at_spaces_and_punctuation() {
        assert_eq!(active_emoji("hello :gri", Some(6), 10), Some((10, "gri")));
        assert_eq!(
            active_emoji("hello :gri_ning", Some(6), 15),
            Some((15, "gri_ning"))
        );
        assert_eq!(active_emoji("hello :gri ", Some(6), 11), None);
        assert_eq!(active_emoji("hello :gri!", Some(6), 11), None);
        assert_eq!(active_emoji("hello gri", Some(6), 9), None);
    }

    #[test]
    fn emoji_shortcodes_rank_ahead_of_name_matches() {
        let grinning = emojis::get("😀").expect("known emoji");
        assert_eq!(emoji_match_score(grinning, "grinning"), Some(0));
        assert_eq!(emoji_match_score(grinning, "grin"), Some(1));
        assert_eq!(emoji_match_score(grinning, "face"), Some(3));
        assert_eq!(emoji_match_score(grinning, "rocket"), None);
    }

    #[test]
    fn completion_offers_skin_tone_capable_emoji() {
        let directory = tempfile::tempdir().unwrap();
        let (app, _events) = App::headless(
            crate::paths::AppDirs::under(directory.path()),
            crate::settings::Settings::default(),
        );
        let offers = |query: &str, emoji: &str| {
            emoji_candidates(&app, query)
                .iter()
                .any(|suggestion| suggestion.emoji == emoji)
        };
        assert!(offers("pregnant", "🤰"));
        assert!(offers("thumbsup", "👍"));
    }
}

#[cfg(test)]
mod reaction_tests {
    use super::*;

    use crate::model::{Delivery, Reaction};

    fn with_reactions(reactions: Vec<Reaction>) -> Message {
        Message {
            id: "m1".into(),
            chat: "a@s.whatsapp.net".into(),
            sender: "a@s.whatsapp.net".into(),
            sender_name: None,
            from_me: false,
            timestamp: 0,
            content: Content::text("hi"),
            status: Delivery::None,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions,
            history_order: None,
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        }
    }

    #[test]
    fn reaction_groups_keep_every_person_and_rank_counts_with_stable_ties() {
        let message = with_reactions(vec![
            reaction(false, "❤️"),
            reaction(true, "👍"),
            reaction(false, "😂"),
            reaction(false, "👍"),
            reaction(false, "🙏"),
        ]);
        let groups = reaction_groups(&message);
        assert_eq!(
            groups
                .iter()
                .map(|(emoji, people)| (*emoji, people.len()))
                .collect::<Vec<_>>(),
            [("👍", 2), ("❤️", 1), ("😂", 1), ("🙏", 1)]
        );
        assert!(groups[0].1.iter().any(|reaction| reaction.from_me));
        assert_eq!(
            groups.iter().map(|(_, people)| people.len()).sum::<usize>(),
            5
        );
    }

    fn reaction(from_me: bool, emoji: &str) -> Reaction {
        Reaction {
            sender: if from_me { "me" } else { "them" }.into(),
            from_me,
            emoji: emoji.into(),
        }
    }

    /// The avatar Messages puts beside a run goes to its last message,
    /// bubble or not, and a run ends with another sender or another day.
    #[test]
    fn a_run_ends_with_its_last_message() {
        let from = |sender: &str, timestamp: i64| Message {
            sender: sender.into(),
            timestamp,
            ..with_reactions(Vec::new())
        };
        let run = [
            from("a", 0),
            from("a", 60),
            from("b", 120),
            from("b", 2 * 86_400),
        ];
        assert!(!last_of_run(&run, 0));
        assert!(last_of_run(&run, 1));
        // Another day starts another run, from the same sender too.
        assert!(last_of_run(&run, 2));
        assert!(last_of_run(&run, 3));
    }

    #[test]
    fn only_our_own_reaction_counts_as_chosen() {
        let message = with_reactions(vec![reaction(false, "😂"), reaction(true, "❤️")]);
        assert_eq!(own_reaction(&message), Some("❤️"));
        assert_eq!(quick_reactions(&message, &[]), QUICK_REACTIONS.to_vec());
        assert_eq!(
            own_reaction(&with_reactions(vec![reaction(false, "😂")])),
            None
        );
    }

    #[test]
    fn quick_reactions_start_with_preferences_and_fill_with_unique_defaults() {
        let message = with_reactions(Vec::new());
        let preferred = vec![("🦀".into(), 5), ("👍".into(), 2), ("invalid".into(), 1)];
        let quick = quick_reactions(&message, &preferred);
        assert_eq!(&quick[..2], &["🦀", "👍"]);
        assert_eq!(quick.len(), 6);
        assert_eq!(quick.iter().filter(|&&emoji| emoji == "👍").count(), 1);
    }

    #[test]
    fn an_unusual_reaction_of_ours_joins_the_quick_row() {
        let message = with_reactions(vec![reaction(true, "🦀")]);
        let quick = quick_reactions(&message, &[]);
        assert_eq!(quick.len(), QUICK_REACTIONS.len() + 1);
        assert_eq!(quick.last(), Some(&"🦀"));
    }

    #[test]
    fn reaction_choice_toggles_or_replaces_our_emoji() {
        assert_eq!(reaction_choice(None, "🦀"), "🦀");
        assert_eq!(reaction_choice(Some("🦀"), "🦀"), "");
        assert_eq!(reaction_choice(Some("👍"), "🦀"), "🦀");
        assert_eq!(reaction_choice(Some("❤️"), "❤️"), "");
    }

    #[test]
    fn another_senders_custom_reaction_is_kept_on_the_message() {
        let message = with_reactions(vec![reaction(false, "🏆")]);
        assert_eq!(own_reaction(&message), None);
        assert_eq!(message.reactions[0].emoji, "🏆");
        assert!(!message.reactions[0].from_me);
        assert_eq!(quick_reactions(&message, &[]), QUICK_REACTIONS.to_vec());
    }
}
