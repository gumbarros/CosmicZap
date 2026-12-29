//! The open chat: its header, pinned messages, transcript and composer.
//!
//! The transcript is anchored at its bottom, so older messages arriving above
//! never move what is being read. Only a window of the newest messages is
//! built; it grows as the reader nears its top.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use cosmic::iced::core::widget::Operation;
use cosmic::iced::core::widget::operation::{Outcome, Scrollable, scrollable::AbsoluteOffset};
use cosmic::iced::keyboard::{Key, Modifiers, key::Named};
use cosmic::iced::{Alignment, Length, Rectangle, Vector};
use cosmic::{Apply, theme, widget};

use super::{chats, composer, message};
use crate::menu::{self, Item, item};
use crate::model::{Element, Message, Model, Task, edit, edit_task, toggle};
use crate::{list, look};
use cosmiczap_core::app::{App, Conversation, JumpHighlight};
use cosmiczap_core::audio::State;
use cosmiczap_core::list_nav::Step;
use cosmiczap_core::model::{AccountId, Action, Chat, ChatId, Dialog, Message as Item_, Scroll};
use cosmiczap_core::settings::WallpaperColor;
use cosmiczap_core::ui::conversation as rules;
use cosmiczap_core::util;

const TRANSCRIPT: &str = "transcript";
/// Messages built when a chat opens, and how many more at a time.
const WINDOW: usize = 80;
const MORE: usize = 60;
/// This close to the end counts as being at the end.
const END: f32 = 24.0;
/// How long the date over the messages stays after they stop moving.
const DATE_HOLD: Duration = Duration::from_secs(1);
const PIN: &str = "pin-shown";

/// How much of the open chat is drawn, and where the reader is in it.
#[derive(Default)]
pub struct Transcript {
    chat: Option<(AccountId, ChatId)>,
    /// The oldest message drawn. `None` draws the newest [`WINDOW`].
    first: Option<String>,
    newest: Option<String>,
    /// Distance from the bottom.
    offset: f32,
    view: f32,
    content: f32,
    /// The reader scrolled since the chat last stuck to its end.
    moved: bool,
    /// Messages were added below while the reader was further up.
    grown: bool,
    seek: Option<Seek>,
    /// What older history was last asked for, so it is asked for once.
    asked: Option<Asked>,
    /// A time in the day at the top of the view, when its separator is above.
    day: Option<i64>,
    /// When the reader last scrolled.
    scrolled: Option<Instant>,
}

type Asked = (Option<String>, bool, bool, bool);

#[derive(Clone)]
struct Seek {
    id: String,
    align: Align,
    tries: u8,
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Top,
    Middle,
    /// Only as far as shows it whole.
    Nearest,
}

impl Transcript {
    fn at_bottom(&self) -> bool {
        self.offset <= END
    }

    fn above(&self) -> f32 {
        (self.content - self.view - self.offset).max(0.0)
    }

    /// Index of the first message drawn.
    fn start(&self, messages: &[Item_], selecting: bool) -> usize {
        let mut start = self
            .first
            .as_ref()
            .and_then(|first| messages.iter().position(|message| message.id == *first))
            .unwrap_or_else(|| messages.len().saturating_sub(WINDOW));
        // An album is one row: start with its first picture.
        while !selecting && start > 0 && rules::album_continues(messages, start) {
            start -= 1;
        }
        start
    }
}

fn row_id(message: &str) -> widget::Id {
    widget::Id::new(format!("message-{message}"))
}

fn row_key(id: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

// --- going to a message --------------------------------------------------

/// Scrolls the transcript to a row. Outputs whether the row was drawn.
struct Reach {
    row: widget::Id,
    align: Align,
    found: Option<Rectangle>,
    done: bool,
}

/// Offset from the bottom that shows `row` in a view of `view` height over
/// content of `content` height. `row` is its top and height in the content.
fn offset_for(row: (f32, f32), view: f32, content: f32, top: f32, align: Align) -> Option<f32> {
    let (at, height) = row;
    let most = (content - view).max(0.0);
    let wanted = match align {
        Align::Top => at - 48.0,
        Align::Middle => at - ((view - height) / 2.0).max(16.0),
        Align::Nearest if at < top + 8.0 => at - 8.0,
        Align::Nearest if at + height > top + view - 8.0 => at + height + 8.0 - view,
        Align::Nearest => return None,
    };
    Some(most - wanted.clamp(0.0, most))
}

impl Operation<bool> for Reach {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<bool>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        if id == Some(&self.row) {
            self.found = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        if id != Some(&list::id(TRANSCRIPT)) {
            return;
        }
        let Some(row) = self.found else {
            return;
        };
        self.done = true;
        if let Some(y) = offset_for(
            (row.y - content.y, row.height),
            bounds.height,
            content.height,
            translation.y,
            self.align,
        ) {
            state.scroll_to(AbsoluteOffset {
                x: None,
                y: Some(y),
            });
        }
    }

    fn finish(&self) -> Outcome<bool> {
        Outcome::Some(self.done)
    }
}

fn day_id(timestamp: i64) -> widget::Id {
    widget::Id::new(format!("day-{:?}", util::day_key(timestamp)))
}

/// Finds which day is at the top of the transcript.
struct TopDay {
    /// The separators drawn, oldest first, each with a time in its day.
    days: Vec<(widget::Id, i64)>,
    /// The day of messages drawn above the first separator.
    before: Option<i64>,
    tops: Vec<(f32, i64)>,
    top: Option<f32>,
}

/// The day whose separator is the last one above `top`.
fn day_at(tops: &[(f32, i64)], top: f32, before: Option<i64>) -> Option<i64> {
    tops.iter()
        .rfind(|(at, _)| *at < top)
        .map(|(_, day)| *day)
        .or(before)
}

impl Operation<Option<i64>> for TopDay {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<i64>>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        if let Some((_, day)) = self.days.iter().find(|(day, _)| id == Some(day)) {
            self.tops.push((bounds.y, *day));
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        _bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&list::id(TRANSCRIPT)) {
            self.top = Some(content.y + translation.y);
        }
    }

    fn finish(&self) -> Outcome<Option<i64>> {
        Outcome::Some(
            self.top
                .and_then(|top| day_at(&self.tops, top, self.before)),
        )
    }
}

fn find_day(model: &Model) -> Task {
    let app = &model.app;
    let Some((chat, conversation)) = app
        .current_chat()
        .and_then(|chat| Some((chat, app.conversations.get(&chat.id)?)))
    else {
        return Task::none();
    };
    let messages = &conversation.messages;
    let start = model.transcript.start(messages, app.selecting_in(&chat.id));
    let mut previous = start.checked_sub(1).map(|at| messages[at].timestamp);
    let before = previous.and(messages.get(start)).map(|m| m.timestamp);
    let mut days = Vec::new();
    for message in &messages[start..] {
        if previous.map(util::day_key) != Some(util::day_key(message.timestamp)) {
            days.push((day_id(message.timestamp), message.timestamp));
        }
        previous = Some(message.timestamp);
    }
    cosmic::iced::runtime::task::widget(TopDay {
        days,
        before,
        tops: Vec::new(),
        top: None,
    })
    .map(|day| cosmic::Action::App(edit("day in view", move |model| model.transcript.day = day)))
}

fn reach(seek: &Seek) -> Task {
    let again = seek.clone();
    cosmic::iced::runtime::task::widget(Reach {
        row: row_id(&seek.id),
        align: seek.align,
        found: None,
        done: false,
    })
    .map(move |done| {
        let again = again.clone();
        cosmic::Action::App(if done {
            Message::None
        } else {
            // The row is built with the next view.
            edit("seek again", move |model| {
                if again.tries > 0 && model.transcript.seek.is_none() {
                    model.transcript.seek = Some(Seek {
                        tries: again.tries - 1,
                        ..again.clone()
                    });
                }
            })
        })
    })
}

fn scroll_to(offset: f32) -> Task {
    cosmic::iced::widget::operation::scroll_to(
        list::id(TRANSCRIPT),
        cosmic::iced::widget::scrollable::AbsoluteOffset {
            x: None,
            y: Some(offset),
        },
    )
}

// --- view ----------------------------------------------------------------

pub fn view(model: &Model) -> Element<'_> {
    let app = &model.app;
    let Some(chat) = app.current_chat() else {
        return empty(model);
    };
    let column = widget::column::with_capacity(5)
        .push(header(model, chat))
        .push_maybe(voice(model))
        .push_maybe(pins(model, chat))
        .push(transcript(model, chat))
        .push(widget::container(composer::view(model)).padding([8, 12]));
    let target = widget::dnd_destination::dnd_destination_for_data::<Dropped, _>(
        column,
        |files, _action| match files {
            Some(Dropped(files)) => Message::Dropped(files),
            None => Message::Dragging(false),
        },
    )
    .on_enter(|_, _, _| Message::Dragging(true))
    .on_leave(|| Message::Dragging(false));
    target.into()
}

/// Files dragged from another application.
struct Dropped(Vec<std::path::PathBuf>);

impl mime::AllowedMimeTypes for Dropped {
    fn allowed() -> std::borrow::Cow<'static, [String]> {
        vec!["text/uri-list".to_owned()].into()
    }
}

impl TryFrom<(Vec<u8>, String)> for Dropped {
    type Error = std::string::FromUtf8Error;

    fn try_from((data, _): (Vec<u8>, String)) -> Result<Self, Self::Error> {
        Ok(Self(super::files_of(&String::from_utf8(data)?)))
    }
}

fn empty(model: &Model) -> Element<'_> {
    let app = &model.app;
    let line = if app.chats.is_empty() {
        model.tr("Your chats appear on the left as they load.")
    } else {
        model.tr("Select a chat on the left.")
    };
    widget::column::with_capacity(4)
        .push(look::symbol("user-available-symbolic", 64))
        .push(widget::text::title3(crate::NAME))
        .push(widget::text::body(line))
        .spacing(12)
        .align_x(Alignment::Center)
        .apply(widget::container)
        .center(Length::Fill)
        .into()
}

fn header<'a>(model: &'a Model, chat: &'a Chat) -> Element<'a> {
    let app = &model.app;
    let title = app.chat_title(chat);
    let (line, colour) = rules::subtitle(app, chat);
    let line: Element<'_> = if colour == app.palette.accent {
        chats::line(look::accent_text(line)).into()
    } else {
        chats::line(look::hint(line)).into()
    };
    let picture = look::avatar(model.avatar(&chat.id), &title, 36.0);
    let mut name = widget::row::with_capacity(2)
        .push(chats::line(widget::text::heading(title.clone())))
        .spacing(6)
        .align_y(Alignment::Center);
    if chat.disappearing_timer().is_some() {
        name = name.push(look::symbol("alarm-symbolic", 14));
    }
    let about = widget::row::with_children(vec![
        picture,
        widget::column::with_children(vec![name.into(), line]).into(),
    ])
    .spacing(10)
    .align_y(Alignment::Center)
    .apply(widget::button::custom)
    .class(theme::Button::Text)
    .padding([4, 8])
    .width(Length::Fill)
    .name(title)
    .on_press(Message::Do(Action::OpenInfo(chat.id.clone())));

    let here = app.call_live_here(&chat.id);
    let callable =
        rules::callable(chat, app.me.as_deref()) && (here || !app.blocklist.contains(&chat.id));
    let community = app.community_of_chat(chat);
    // A narrow pane keeps the name and folds the buttons into the menu.
    let folded = pane_width(model) < 460.0 && !here;
    let mut row = widget::row::with_capacity(6)
        .push(about)
        .spacing(4)
        .align_y(Alignment::Center);
    if here {
        row = row.push(look::icon_button(
            "call-stop-symbolic",
            model.tr("Hang up"),
            Some(Message::Do(Action::HangupCall)),
        ));
    } else if callable && !folded {
        row = row
            .push(look::icon_button(
                "call-start-symbolic",
                model.tr("Voice call"),
                Some(Message::Do(Action::StartCall(chat.id.clone()))),
            ))
            .push(look::icon_button(
                "camera-video-symbolic",
                model.tr("Video call"),
                Some(Message::Do(Action::StartVideoCall(chat.id.clone()))),
            ));
    }
    let search = if app.chat_search_open {
        Action::CloseChatSearch
    } else {
        Action::OpenChatSearch
    };
    if !folded {
        row = row.push(look::icon_button(
            "edit-find-symbolic",
            format!("{} (Ctrl+F)", model.tr("Search messages")),
            Some(Message::Do(search.clone())),
        ));
        if let Some(community) = community {
            row = row.push(super::communities::switcher(model, community));
        }
    }
    let more = look::icon_button(
        "view-more-symbolic",
        model.tr("More"),
        Some(toggle("chat-more")),
    );
    row = row.push(menu::button(model, "chat-more", more, || {
        let mut items = Vec::new();
        if folded {
            items.push(item(
                model.tr("Search messages"),
                "edit-find-symbolic",
                search,
            ));
            if callable {
                items.push(item(
                    model.tr("Voice call"),
                    "call-start-symbolic",
                    Action::StartCall(chat.id.clone()),
                ));
                items.push(item(
                    model.tr("Video call"),
                    "camera-video-symbolic",
                    Action::StartVideoCall(chat.id.clone()),
                ));
            }
            if let Some(community) = community {
                items.push(item(
                    model.tr("View community"),
                    "system-users-symbolic",
                    Action::OpenCommunity(community.id.clone()),
                ));
            }
            items.push(Item::Divider);
        }
        items.extend(more_items(model, chat));
        items
    }));
    widget::container(row)
        .padding([6, 8])
        .width(Length::Fill)
        .into()
}

fn more_items(model: &Model, chat: &Chat) -> Vec<Item> {
    let app = &model.app;
    let id = &chat.id;
    let when = |on: bool, label: String, icon, action: Action| {
        if on {
            item(label, icon, action)
        } else {
            menu::disabled(label, icon)
        }
    };
    let mut items = vec![
        item(
            model.tr("Info"),
            "dialog-information-symbolic",
            Action::OpenInfo(id.clone()),
        ),
        item(
            model.tr("Select messages"),
            "object-select-symbolic",
            Action::StartSelection,
        ),
        item(
            if chat.pinned {
                model.tr("Unpin")
            } else {
                model.tr("Pin to top")
            },
            "view-pin-symbolic",
            Action::SetPinned(id.clone(), !chat.pinned),
        ),
        item(
            if chat.archived {
                model.tr("Unarchive")
            } else {
                model.tr("Archive")
            },
            "folder-symbolic",
            Action::SetArchived(id.clone(), !chat.archived),
        ),
        when(
            !chat.locked && app.chat_export.is_none(),
            model.tr("Export chat…"),
            "document-save-symbolic",
            Action::ShowDialog(Dialog::ExportChat {
                chat: id.clone(),
                include_media: false,
            }),
        ),
    ];
    items.extend(chats::block(model, id));
    items.push(when(
        app.is_connected(),
        model.tr("Clear chat"),
        "edit-clear-all-symbolic",
        Action::ShowDialog(Dialog::ConfirmClearChat(id.clone())),
    ));
    items.push(Item::Divider);
    if chat.can_leave(&app.our_ids()) {
        items.push(item(
            if chat.is_channel() {
                model.tr("Leave channel")
            } else {
                model.tr("Leave group")
            },
            "system-log-out-symbolic",
            Action::ShowDialog(Dialog::ConfirmLeaveGroup(id.clone())),
        ));
    }
    if let Some(phone) = chat.phone() {
        items.push(item(
            model.tr("Copy number"),
            "edit-copy-symbolic",
            Action::CopyText(format!("+{phone}")),
        ));
    }
    items.push(item(
        model.tr("Close chat"),
        "window-close-symbolic",
        Action::CloseChat,
    ));
    items
}

/// A voice message of another chat that plays on.
fn voice(model: &Model) -> Option<Element<'_>> {
    let app = &model.app;
    let (chat, message) = app.voice_elsewhere()?;
    let status = app.player.status(&message);
    let playing = status.state == State::Playing;
    let title = app.voice_chat_title(&chat);
    let fraction = if status.total.is_zero() {
        0.0
    } else {
        status.position.as_secs_f32() / status.total.as_secs_f32()
    };
    let (icon, label) = if playing {
        ("media-playback-pause-symbolic", model.tr("Pause"))
    } else {
        ("media-playback-start-symbolic", model.tr("Play"))
    };
    let open = chats::line(widget::text::body(title.clone()))
        .width(Length::Fill)
        .apply(widget::button::custom)
        .class(theme::Button::Text)
        .width(Length::Fill)
        .name(
            model
                .tr("Voice message playing in {chat}")
                .replace("{chat}", &title),
        )
        .on_press(Message::Do(Action::OpenMessage { chat, message }));
    let row = widget::row::with_children(vec![
        look::icon_button(icon, label, Some(Message::Do(Action::ToggleVoice))),
        open.into(),
        look::hint(util::duration(status.position.as_secs() as u32)).into(),
        look::icon_button(
            "window-close-symbolic",
            model.tr("Stop"),
            Some(Message::Do(Action::StopVoice)),
        ),
    ])
    .spacing(8)
    .align_y(Alignment::Center);
    Some(
        widget::column::with_children(vec![
            widget::container(row).padding([2, 12]).into(),
            widget::determinate_linear(fraction.clamp(0.0, 1.0))
                .girth(2.0)
                .into(),
        ])
        .into(),
    )
}

/// One pinned message at a time; a click goes to it and shows the next.
fn pins<'a>(model: &'a Model, chat: &'a Chat) -> Option<Element<'a>> {
    let app = &model.app;
    let rows = rules::live_pins(
        app.chat_pins.get(&chat.id).map_or(&[][..], Vec::as_slice),
        util::now(),
    );
    if rows.is_empty() {
        return None;
    }
    let shown = rules::shown_pin(&rows, Some(model.value(PIN)));
    let row = &rows[shown];
    let next = rows[rules::next_pin(rows.len(), shown)].id.clone();
    let open = Action::OpenMessage {
        chat: chat.id.clone(),
        message: row.id.clone(),
    };
    let text = pin_text(model, row);
    let name = model
        .tr("Pinned message {index} of {count}: {text}")
        .replace("{index}", &(shown + 1).to_string())
        .replace("{count}", &rows.len().to_string())
        .replace("{text}", &text);
    let count = (rows.len() > 1).then(|| look::hint(format!("{}/{}", shown + 1, rows.len())));
    Some(
        widget::row::with_capacity(3)
            .push(look::symbol("view-pin-symbolic", 16))
            .push(chats::line(widget::text::body(text)).width(Length::Fill))
            .push_maybe(count)
            .spacing(10)
            .align_y(Alignment::Center)
            .apply(widget::button::custom)
            .class(theme::Button::ListItem([0.0; 4]))
            .padding([8, 16])
            .width(Length::Fill)
            .name(name)
            .on_press(Message::Batch(vec![
                Message::Do(open),
                edit("next pin", move |model| {
                    model.values.insert(PIN, next.clone());
                }),
            ]))
            .into(),
    )
}

fn pin_text(model: &Model, row: &cosmiczap_core::archive::Pinned) -> String {
    cosmiczap_core::markup::plain(&model.app.resolve_mention_tokens(&row.text), &[])
}

fn list_width(model: &Model) -> f32 {
    if super::rail_mode(model) {
        0.0
    } else {
        model.app.settings.sidebar_width.clamp(240.0, 480.0)
    }
}

/// How wide the chat is, beside the lists and panes.
fn pane_width(model: &Model) -> f32 {
    if model.narrow() {
        return model.size.width;
    }
    let side = if model.size.width >= 1020.0
        && (model.app.info_visible() || model.app.chat_search_visible())
    {
        340.0
    } else {
        0.0
    };
    (model.size.width - super::rail::RAIL_WIDTH - 16.0 - list_width(model) - side).max(280.0)
}

fn chip<'a>(text: String) -> Element<'a> {
    widget::text::caption(text)
        .apply(widget::container)
        .padding([3, 12])
        .class(theme::Container::Card)
        .apply(widget::container)
        .center_x(Length::Fill)
        .padding([6, 0])
        .into()
}

fn transcript<'a>(model: &'a Model, chat: &'a Chat) -> Element<'a> {
    let app = &model.app;
    let state = &model.transcript;
    let Some(conversation) = app.conversations.get(&chat.id) else {
        return wallpaper(model, pane_width(model));
    };
    let messages = &conversation.messages;
    let selecting = app.selecting_in(&chat.id);
    let start = state.start(messages, selecting);
    let width = pane_width(model);
    let bubble = (width - 36.0 - 36.0 - message::CONTROLS).clamp(200.0, 560.0);

    let mut rows: Vec<(u64, Element<'a>)> = Vec::with_capacity(messages.len() - start + 8);
    if start == 0 {
        rows.push((0, top_of_history(model, chat, conversation)));
    }
    let divider = app
        .unread_divider
        .as_ref()
        .filter(|divider| divider.chat == chat.id && divider.count > 0)
        .and_then(|divider| {
            rules::unread_divider_message(messages, divider.count)
                .map(|message| (message.id.as_str(), divider.count))
        });
    let notices = rules::pin_notices_in_time_order(
        app.chat_pins.get(&chat.id).map_or(&[][..], Vec::as_slice),
    );
    let names = |id: &str, hint: Option<&str>| app.display_name_or(id, hint);
    let notice = |row: &cosmiczap_core::archive::Pinned| {
        (
            row_key(&format!("pin-{}", row.id)),
            chip(rules::pin_notice_label(app.locale, row, &names)),
        )
    };
    let mut placed = start.checked_sub(1).map_or(0, |before| {
        rules::notices_above(&notices, messages[before].timestamp)
    });
    let selected = app
        .selection
        .as_ref()
        .filter(|(selected, _)| *selected == chat.id)
        .map(|(_, selected)| selected.as_slice());
    let now = model.host.time();
    let flashing = app
        .jump_highlight
        .as_ref()
        .filter(|jump| {
            jump.chat == chat.id
                && jump
                    .since
                    .is_none_or(|since| now - since <= JumpHighlight::DURATION)
        })
        .map(|jump| jump.message.as_str());
    let cursor = model
        .list_focused
        .then(|| {
            app.message_cursor
                .get(&chat.id)
                .or(messages.last().map(|message| &message.id))
        })
        .flatten()
        .map(String::as_str);

    let mut at = start;
    while at < messages.len() {
        let message = &messages[at];
        let previous = at.checked_sub(1).map(|before| &messages[before]);
        let new_day = previous.is_none_or(|previous| {
            util::day_key(previous.timestamp) != util::day_key(message.timestamp)
        });
        if new_day {
            rows.push((
                row_key(&format!("day-{:?}", util::day_key(message.timestamp))),
                widget::container(chip(util::day_label(app.locale, message.timestamp)))
                    .id(day_id(message.timestamp))
                    .into(),
            ));
        }
        let due = placed + rules::notices_above(&notices[placed..], message.timestamp);
        rows.extend(notices[placed..due].iter().map(notice));
        placed = due;
        let album = (!selecting)
            .then(|| rules::album_run(messages, at))
            .flatten();
        let count = album.map_or(1, <[_]>::len);
        let held = &messages[at..at + count];
        if let Some((_, unread)) = divider.filter(|(id, _)| held.iter().any(|m| m.id == *id)) {
            let label = cosmiczap_core::i18n::ngettext(
                app.locale,
                "{} unread message",
                "{} unread messages",
                unread,
            )
            .replace("{}", &unread.to_string());
            rows.push((row_key("unread-divider"), chip(label)));
        }
        let place = message::Place {
            first: new_day || previous.is_none_or(|previous| !rules::same_run(previous, message)),
            last: rules::last_of_run(messages, at + count - 1),
            selected: selected.map(|selected| selected.contains(&message.id)),
            highlighted: held
                .iter()
                .any(|m| flashing == Some(&m.id) || cursor == Some(&m.id)),
            width: bubble,
        };
        let row = match album {
            Some(album) => message::album(model, &album.iter().collect::<Vec<_>>(), place),
            None => message::view(model, message, place),
        };
        let row: Element<'a> = if model.modifiers.command()
            && !selecting
            && cosmiczap_core::app::can_select(&message.content)
        {
            widget::mouse_area(row)
                .on_press(Message::Do(Action::SelectMessage(message.id.clone())))
                .into()
        } else {
            row
        };
        rows.push((
            row_key(&message.id),
            widget::container(row)
                .id(row_id(&message.id))
                .width(Length::Fill)
                .padding([if place.first { 6 } else { 1 }, 0, 1, 0])
                .into(),
        ));
        at += count;
    }
    rows.extend(notices[placed..].iter().map(notice));

    let list = list::keyed(rows)
        .apply(widget::container)
        .width(Length::Fill)
        .padding([8, 18]);
    let list = widget::scrollable(list)
        .id(list::id(TRANSCRIPT))
        .anchor_bottom()
        .width(Length::Fill)
        .height(Length::Fill)
        .on_scroll(|viewport| {
            let offset = viewport.absolute_offset().y;
            let view = viewport.bounds().height;
            let content = viewport.content_bounds().height;
            edit_task("scroll transcript", move |model| {
                scrolled(model, offset, view, content)
            })
        });
    let list = menu::context_when(
        widget::mouse_area(list)
            .on_press(edit("read done", |model| {
                if model.app.selection.is_none() {
                    model.app.actions.push(Action::FocusComposer);
                }
            }))
            .on_enter(edit("pointer over transcript", |model| {
                model.pointer_in_transcript = true;
            }))
            .on_exit(edit("leave transcript", |model| {
                model.pointer_in_transcript = false;
            })),
        model.value(message::BUBBLE).is_empty(),
        || {
            vec![item(
                model.tr("Close chat"),
                "window-close-symbolic",
                Action::CloseChat,
            )]
        },
    );
    let mut layers = vec![wallpaper(model, width), list];
    if let Some(day) = state.day
        && state
            .scrolled
            .is_some_and(|scrolled| scrolled.elapsed() < DATE_HOLD)
    {
        layers.push(chip(util::day_label(app.locale, day)));
    }
    if !state.at_bottom() {
        layers.push(newest(model, chat));
    }
    cosmic::iced::widget::stack(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .apply(widget::container)
        .clip(true)
        .height(Length::Fill)
        .into()
}

/// The button that returns to the newest message.
fn newest<'a>(model: &'a Model, chat: &'a Chat) -> Element<'a> {
    let button = look::raised_button(
        "go-down-symbolic",
        model.tr("Newest message"),
        Message::Do(Action::ScrollToBottom),
    );
    widget::column::with_capacity(2)
        .push_maybe((chat.unread > 0).then(|| look::badge(chat.unread, false)))
        .push(button)
        .align_x(Alignment::Center)
        .apply(widget::container)
        .align_right(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(14)
        .into()
}

/// The chosen picture, or the chosen colour with the doodles over it.
fn wallpaper(model: &Model, width: f32) -> Element<'_> {
    let app = &model.app;
    if let Some(image) = model.wallpaper_image() {
        return widget::image(image)
            .content_fit(cosmic::iced::ContentFit::Cover)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    let look = app.wallpaper();
    // "Theme" is the desktop's own background.
    let themed = app.settings.wallpaper_color_for(app.palette.dark) == WallpaperColor::Theme;
    let fill = look::color(look.color);
    let doodles: Element<'_> = if look.doodles {
        const TILE: (f32, f32) = (374.0, 666.0);
        let handle = widget::svg::Handle::from_memory(cosmiczap_core::wallpaper::DEFAULT_SVG);
        let ink = look::color(cosmiczap_core::wallpaper::doodle_ink(look.color));
        let across = (width / TILE.0).ceil().max(1.0) as usize;
        let down = (model.size.height / TILE.1).ceil().max(1.0) as usize;
        let row = || {
            widget::row::with_children((0..across).map(|_| {
                widget::svg(handle.clone())
                    .width(Length::Fixed(TILE.0))
                    .height(Length::Fixed(TILE.1))
                    // The last row and column get only the space that is
                    // left: cut those tiles rather than shrink them.
                    .content_fit(cosmic::iced::ContentFit::None)
                    .opacity(ink.a)
                    .class(theme::Svg::custom(move |_| {
                        cosmic::iced::widget::svg::Style {
                            color: Some(cosmic::iced::Color { a: 1.0, ..ink }),
                        }
                    }))
                    .into()
            }))
            .into()
        };
        widget::column::with_children((0..down).map(|_| row())).into()
    } else {
        widget::space().into()
    };
    widget::container(doodles)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .class(theme::Container::custom(move |_| {
            cosmic::iced::widget::container::Style {
                background: (!themed).then_some(cosmic::iced::Background::Color(fill)),
                ..Default::default()
            }
        }))
        .into()
}

fn top_of_history<'a>(
    model: &'a Model,
    chat: &'a Chat,
    conversation: &Conversation,
) -> Element<'a> {
    let app = &model.app;
    let spinner = || widget::indeterminate_circular().size(18.0);
    let mut column = widget::column::with_capacity(3)
        .spacing(8)
        .align_x(Alignment::Center);
    if !conversation.complete {
        if conversation.loading_older || conversation.messages.is_empty() {
            column = column.push(spinner());
        }
    } else if conversation.fetching_phone {
        column = column.push(
            widget::row::with_children(vec![
                spinner().into(),
                look::hint(model.tr("Loading older messages from your phone…")).into(),
            ])
            .spacing(10)
            .align_y(Alignment::Center),
        );
    } else {
        if conversation.messages.is_empty() {
            column = column.push(chip(model.tr("No messages here yet")));
        }
        if rules::phone_history_link_offered(
            app.account().settings.history_prefetch,
            app.is_connected(),
            conversation,
        ) {
            column = column.push(
                widget::button::link(model.tr("Load older messages from your phone"))
                    .on_press(Message::Do(Action::FetchOlder(chat.id.clone()))),
            );
        }
    }
    widget::container(column)
        .center_x(Length::Fill)
        .padding([10, 0])
        .into()
}

// --- scrolling -----------------------------------------------------------

/// The transcript moved, or its content or view changed size.
fn scrolled(model: &mut Model, offset: f32, view: f32, content: f32) -> Task {
    let state = &mut model.transcript;
    let grew = content - state.content;
    let moved = (offset - state.offset).abs() > 0.5;
    let known = state.content > 0.0;
    let was_at_bottom = state.at_bottom();
    state.offset = offset;
    state.view = view;
    state.content = content;
    if state.grown && known && grew.abs() > 0.5 {
        // Messages arrived below: keep what is being read where it is.
        state.grown = false;
        if !state.at_bottom() {
            state.offset = offset + grew;
            return scroll_to(state.offset);
        }
    }
    if state.at_bottom() {
        state.moved = false;
    } else if moved {
        state.moved = true;
        model.app.scroll_to_bottom = false;
    }
    // Following new messages at the end is not scrolling.
    if !moved || (state.at_bottom() && was_at_bottom) {
        return Task::none();
    }
    state.scrolled = Some(Instant::now());
    let _ = model.wake.send(DATE_HOLD + Duration::from_millis(30));
    find_day(model)
}

pub fn settle(model: &mut Model) -> Task {
    model.sync_wallpaper();
    let messages = message::settle(model);
    let Some(chat) = model.app.current_chat().map(|chat| chat.id.clone()) else {
        model.transcript = Transcript::default();
        model.app.messages_focused = false;
        model.list_focused = false;
        return messages;
    };
    let mut tasks = vec![messages];
    let key = (model.app.account().id.clone(), chat.clone());
    if model.transcript.chat.as_ref() != Some(&key) {
        model.transcript = Transcript {
            chat: Some(key),
            ..Transcript::default()
        };
        tasks.push(scroll_to(0.0));
    }
    if std::mem::take(&mut model.app.focus_messages) {
        model.list_focused = true;
        // Focusing nothing takes the focus from the field that has it.
        tasks.push(cosmic::iced::runtime::widget::operation::focus(list::id(
            TRANSCRIPT,
        )));
    }
    model.app.messages_focused = model.list_focused;

    follow(model, &chat);
    if let Some(seek) = model.transcript.seek.take() {
        show_from(model, &chat, &seek.id);
        tasks.push(reach(&seek));
    } else if model.app.scroll_to_bottom || model.app.scroll_to_bottom_forced {
        model.app.scroll_to_bottom = false;
        model.app.scroll_to_bottom_forced = false;
        if model.transcript.offset > 0.0 {
            tasks.push(scroll_to(0.0));
        }
        // Back at the end, the messages read on the way up are let go.
        model.transcript.first = None;
    }
    if let Some(page) = model.app.scroll_page.take() {
        let state = &model.transcript;
        let most = (state.content - state.view).max(0.0);
        let to = match page {
            Scroll::PageUp => state.offset + state.view * 0.9,
            Scroll::PageDown => state.offset - state.view * 0.9,
            Scroll::Top => most,
            Scroll::Bottom => 0.0,
        };
        tasks.push(scroll_to(to.clamp(0.0, most)));
    }
    model.app.at_bottom = model.transcript.at_bottom();
    grow(model, &chat);
    Task::batch(tasks)
}

/// Turns what the core wants in view into a place to go.
fn follow(model: &mut Model, chat: &str) {
    let time = model.host.time();
    let app = &mut model.app;
    let state = &mut model.transcript;
    // The account's field itself, so the window's can change beside it.
    let Some(conversation) = app.accounts[app.active].conversations.get(chat) else {
        return;
    };
    let messages = &conversation.messages;
    let newest = messages.last().map(|message| message.id.clone());
    if newest != state.newest {
        state.grown = state.newest.is_some() && !state.at_bottom();
        state.newest = newest;
    }
    let row_of = |id: &str| {
        // Only an album's first picture has a row of its own.
        let mut at = messages.iter().position(|message| message.id == id)?;
        while at > 0 && rules::album_continues(messages, at) {
            at -= 1;
        }
        Some(messages[at].id.clone())
    };
    let place = |id, align| Seek {
        id,
        align,
        tries: 4,
    };
    let divider = app
        .unread_divider
        .as_mut()
        .filter(|divider| divider.chat == chat && !divider.placed);
    if let Some(anchor) = &app.scroll_anchor {
        if let Some(id) = row_of(anchor) {
            state.seek = Some(place(id, Align::Middle));
            app.scroll_anchor = None;
            app.scroll_to_bottom = false;
            // The message jumped to wins over the unread divider.
            if let Some(divider) = divider {
                divider.placed = true;
            }
        } else if !conversation.loading_older
            && !conversation.fetching_phone
            && (conversation.complete || !messages.is_empty())
        {
            app.scroll_anchor = None;
        }
    } else if let Some(divider) = divider
        && !messages.is_empty()
    {
        divider.placed = true;
        if divider.count > 0
            && let Some(id) = rules::unread_divider_message(messages, divider.count)
                .and_then(|message| row_of(&message.id))
        {
            state.seek = Some(place(id, Align::Top));
            app.scroll_to_bottom = false;
        }
    }
    if std::mem::take(&mut app.reveal_cursor)
        && let Some(id) = app.message_cursor.get(chat).and_then(|id| row_of(id))
    {
        state.seek = Some(place(id, Align::Nearest));
    }
    if let Some(jump) = &mut app.jump_highlight
        && jump.chat == chat
    {
        let since = *jump.since.get_or_insert(time);
        let left = JumpHighlight::DURATION - (time - since);
        if left <= 0.0 {
            app.jump_highlight = None;
        } else {
            let _ = model.wake.send(Duration::from_secs_f64(left + 0.05));
        }
    }
}

/// Makes sure the message `id`, and some before it, are drawn.
fn show_from(model: &mut Model, chat: &str, id: &str) {
    let selecting = model.app.selecting_in(chat);
    let Some(conversation) = model.app.conversations.get(chat) else {
        return;
    };
    let messages = &conversation.messages;
    let start = model.transcript.start(messages, selecting);
    if let Some(at) = messages.iter().position(|message| message.id == id)
        && at < start + 10
    {
        model.transcript.first = Some(messages[at.saturating_sub(20)].id.clone());
    }
}

/// Near the top, draws more of what is loaded, then asks for older messages.
fn grow(model: &mut Model, chat: &str) {
    let selecting = model.app.selecting_in(chat);
    let state = &mut model.transcript;
    if state.view <= 0.0 {
        return;
    }
    let Some(conversation) = model.app.conversations.get(chat) else {
        return;
    };
    let messages = &conversation.messages;
    let start = state.start(messages, selecting);
    let above = state.above();
    if state.first.is_none() && !state.at_bottom() && !messages.is_empty() {
        // Hold the window's start while messages arrive below.
        state.first = Some(messages[start].id.clone());
    }
    if start > 0 {
        if above < state.view.max(600.0) {
            state.first = Some(messages[start.saturating_sub(MORE)].id.clone());
        }
        return;
    }
    let fits = state.content <= state.view + 1.0;
    if above >= 80.0 && !fits {
        state.asked = None;
        return;
    }
    let explicit = state.moved && !fits;
    let claim = conversation.fetching_phone && explicit && !conversation.phone_explicit;
    let wanted = if conversation.complete {
        (!conversation.fetching_phone || claim) && !conversation.phone_exhausted
    } else {
        !conversation.loading_older
    };
    let asked = (
        messages.first().map(|message| message.id.clone()),
        conversation.complete,
        explicit,
        conversation.phone_waiting(),
    );
    if wanted && !messages.is_empty() && state.asked.as_ref() != Some(&asked) {
        state.asked = Some(asked);
        model.app.actions.push(Action::LoadOlder {
            chat: chat.to_owned(),
            explicit,
        });
    }
}

// --- keys ----------------------------------------------------------------

/// The message list's keys while it, not the field, has the keyboard, and
/// the keys that scroll the chat from anywhere.
pub fn key(model: &mut Model, key: &Key, modifiers: Modifiers, captured: bool) -> Option<Task> {
    let app = &model.app;
    let chat = app.current_chat()?.id.clone();
    if captured
        || !app.chat_view()
        || app.picker.is_some()
        || app.reaction_target.is_some()
        || (app.call.is_some() && !app.call_surface_hidden)
    {
        return None;
    }
    let plain = modifiers.is_empty();
    if modifiers == Modifiers::ALT && matches!(key.as_ref(), Key::Character("2")) {
        model.app.actions.push(Action::FocusMessages);
        return Some(Task::none());
    }
    if modifiers.command() && !modifiers.alt() && !modifiers.shift() {
        match key.as_ref() {
            Key::Character("c") => {
                let text = rules::selected_text(app).or_else(|| {
                    let message = current(model, &chat)?;
                    match rules::copy_key_action(message, &|id| app.mention_name(id))? {
                        Action::CopyText(text) if model.list_focused => Some(text),
                        _ => None,
                    }
                })?;
                model.app.actions.push(Action::CopyText(text));
                return Some(Task::none());
            }
            Key::Named(Named::End) => {
                model.app.actions.push(Action::ScrollToBottom);
                return Some(Task::none());
            }
            _ => return None,
        }
    }
    if app.recording.is_some() && plain && matches!(key.as_ref(), Key::Named(Named::Enter)) {
        model.app.actions.push(Action::SendRecording);
        return Some(Task::none());
    }
    if model.list_focused {
        let page = ((model.transcript.view / 64.0) as usize).max(1);
        let step = match key.as_ref() {
            Key::Named(Named::ArrowUp) if plain => Some(Step::Previous),
            Key::Named(Named::ArrowDown) if plain => Some(Step::Next),
            Key::Named(Named::Home) if plain => Some(Step::First),
            Key::Named(Named::End) if plain => Some(Step::Last),
            Key::Named(Named::PageUp) if plain => Some(Step::PageUp(page)),
            Key::Named(Named::PageDown) if plain => Some(Step::PageDown(page)),
            _ => None,
        };
        if let Some(step) = step {
            model.app.actions.push(Action::MessageCursor(step));
            return Some(Task::none());
        }
        let actions = act_on(model, &chat, key, modifiers);
        if !actions.is_empty() {
            model.app.actions.extend(actions);
            return Some(Task::none());
        }
    }
    let scroll = match key.as_ref() {
        Key::Named(Named::PageUp) if plain => Scroll::PageUp,
        Key::Named(Named::PageDown) if plain => Scroll::PageDown,
        Key::Named(Named::Home) if plain => Scroll::Top,
        Key::Named(Named::End) if plain => Scroll::Bottom,
        _ => return None,
    };
    model.app.actions.push(Action::ScrollPage(scroll));
    Some(Task::none())
}

/// The message the list's cursor is on: the newest before it moves.
fn current<'a>(model: &'a Model, chat: &str) -> Option<&'a Item_> {
    let conversation = model.app.conversations.get(chat)?;
    model
        .app
        .message_cursor
        .get(chat)
        .and_then(|id| conversation.message(id))
        .or(conversation.messages.last())
}

/// What a key does to the current message, as its menu would.
fn act_on(model: &mut Model, chat: &str, key: &Key, modifiers: Modifiers) -> Vec<Action> {
    if model.app.selecting_in(chat) {
        return Vec::new();
    }
    let Some(message) = current(model, chat) else {
        return Vec::new();
    };
    let app: &App = &model.app;
    let id = message.id.as_str();
    let plain = modifiers.is_empty();
    let shift = modifiers == Modifiers::SHIFT;
    let call = matches!(message.content, cosmiczap_core::model::Content::Call { .. });
    match key.as_ref() {
        Key::Named(Named::F10) if shift => vec![Action::OpenMessageMenu(id.to_owned())],
        Key::Named(Named::Enter) if plain && call => {
            vec![Action::OpenMessageMenu(id.to_owned())]
        }
        Key::Character(" ") if plain && call => vec![Action::OpenMessageMenu(id.to_owned())],
        _ if call => Vec::new(),
        Key::Character("r") if plain && rules::can_reply(&message.content) => {
            vec![Action::Reply(id.to_owned()), Action::FocusComposer]
        }
        Key::Character("g") if plain => message
            .quoted
            .as_ref()
            .map(rules::quote_key_action)
            .into_iter()
            .collect(),
        Key::Character("e") if plain => vec![rules::open_reaction_picker_action(chat, id, true)],
        Key::Character("c") if plain => {
            rules::copy_key_action(message, &|id: &str| app.mention_name(id))
                .into_iter()
                .collect()
        }
        Key::Character("f") if plain && cosmiczap_core::app::can_forward(message) => {
            vec![rules::forward_action(chat, id)]
        }
        Key::Named(Named::Delete) if plain => vec![rules::delete_for_me_action(chat, id)],
        Key::Named(Named::Delete) if shift => {
            match rules::revoke_blocker(message, util::now(), app.moderates(chat)) {
                None => vec![rules::delete_for_everyone_action(chat, id)],
                Some(blocker) => {
                    let text = rules::revoke_refusal_said(app.locale, blocker);
                    model
                        .app
                        .announcer
                        .say(cosmiczap_core::announcer::Category::Status, text);
                    Vec::new()
                }
            }
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jump_counts_its_offset_from_the_bottom() {
        // A row in the middle of a tall chat ends up mid-view.
        let y = offset_for((2000.0, 100.0), 500.0, 4000.0, 3500.0, Align::Middle);
        assert_eq!(y, Some(4000.0 - 500.0 - 1800.0));
        // Near either end the scroll stops there.
        let first = offset_for((0.0, 50.0), 500.0, 4000.0, 0.0, Align::Middle);
        assert_eq!(first, Some(3500.0));
        let last = offset_for((3950.0, 50.0), 500.0, 4000.0, 0.0, Align::Middle);
        assert_eq!(last, Some(0.0));
    }

    #[test]
    fn the_date_is_that_of_the_last_separator_scrolled_away() {
        let tops = [(100.0, 1), (900.0, 2), (1500.0, 3)];
        assert_eq!(day_at(&tops, 50.0, None), None, "its own separator shows");
        assert_eq!(day_at(&tops, 50.0, Some(0)), Some(0));
        assert_eq!(day_at(&tops, 1000.0, None), Some(2));
        assert_eq!(day_at(&tops, 1500.0, None), Some(2), "not yet away");
    }

    #[test]
    fn a_row_already_in_view_stays_where_it_is() {
        let at = |row| offset_for(row, 500.0, 4000.0, 1000.0, Align::Nearest);
        assert_eq!(at((1200.0, 60.0)), None);
        assert_eq!(at((900.0, 60.0)), Some(3500.0 - 892.0));
        assert_eq!(at((1480.0, 60.0)), Some(3500.0 - 1048.0));
    }

    /// Draws the open chat again and again over the state kept from before, as
    /// a window does, with no window.
    #[cfg(feature = "demo")]
    struct Pane {
        model: Model,
        chat: Chat,
        renderer: cosmic::Renderer,
        cache: Option<cosmic::iced::runtime::user_interface::Cache>,
        root: std::path::PathBuf,
    }

    #[cfg(feature = "demo")]
    impl Pane {
        fn new(name: &str) -> Self {
            use cosmic::iced::core::renderer::Headless;

            let root =
                std::env::temp_dir().join(format!("cosmiczap-pane-{name}-{}", std::process::id()));
            let dirs = cosmiczap_core::paths::AppDirs::under(&root);
            dirs.ensure().unwrap();
            let waker = cosmiczap_core::backend::Waker::default();
            let mut app = cosmiczap_core::app::App::demo(&waker, dirs, Default::default());
            cosmiczap_core::demo::populate(&mut app);
            let host = cosmiczap_core::app::host::Host::new(&waker, |_| {});
            let (wake, _) = tokio::sync::mpsc::unbounded_channel();
            let model = Model::new(app, host, wake);
            let chat = model.app.current_chat().unwrap().clone();
            let renderer = cosmic::iced::futures::executor::block_on(cosmic::Renderer::new(
                Default::default(),
                14.0.into(),
                Some("tiny-skia"),
            ))
            .unwrap();
            let mut pane = Self {
                model,
                chat,
                renderer,
                cache: Some(Default::default()),
                root,
            };
            assert!(pane.messages().len() > 3);
            pane.conversation().complete = true;
            pane.draw();
            pane
        }

        fn conversation(&mut self) -> &mut Conversation {
            self.model.app.conversations.get_mut(&self.chat.id).unwrap()
        }

        fn messages(&mut self) -> &mut Vec<Item_> {
            &mut self.conversation().messages
        }

        fn draw(&mut self) {
            use cosmic::iced::{Event, Point, Size, mouse};

            let mut ui = cosmic::iced::runtime::UserInterface::build(
                transcript(&self.model, &self.chat),
                Size::new(800.0, 700.0),
                self.cache.take().unwrap(),
                &mut self.renderer,
            );
            let at = Point::new(400.0, 350.0);
            let _ = ui.update(
                &[Event::Mouse(mouse::Event::CursorMoved { position: at })],
                mouse::Cursor::Available(at),
                &mut self.renderer,
                &mut cosmic::iced::core::clipboard::Null,
                &mut Vec::new(),
            );
            self.cache = Some(ui.into_cache());
        }
    }

    #[cfg(feature = "demo")]
    impl Drop for Pane {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[cfg(feature = "demo")]
    #[test]
    fn the_top_of_history_may_give_its_place_to_a_message() {
        let mut pane = Pane::new("history");
        let last = pane.messages().last().unwrap().clone();
        for at in 0..WINDOW {
            let mut message = last.clone();
            message.id = format!("synced-{at}");
            pane.messages().push(message);
        }
        pane.draw();
        pane.messages().truncate(3);
        pane.draw();
    }

    #[cfg(feature = "demo")]
    #[test]
    fn messages_may_leave_the_transcript_one_by_one() {
        let mut pane = Pane::new("removal");
        while !pane.messages().is_empty() {
            let middle = pane.messages().len() / 2;
            pane.messages().remove(middle);
            pane.draw();
        }
    }

    #[cfg(feature = "demo")]
    #[test]
    fn holding_control_over_the_transcript_keeps_it_drawn() {
        let mut pane = Pane::new("control");
        pane.model.modifiers = Modifiers::CTRL;
        pane.draw();
        pane.model.modifiers = Modifiers::empty();
        pane.draw();
    }
}
