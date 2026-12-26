//! The chat list: search, filters, rows and their menus, and the lists that
//! take its place (starred messages, every account's unread chats, the locked
//! folder and search results).

use crate::look::Clears as _;
use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit};
use cosmic::iced::keyboard::{Key, key::Named};
use cosmic::iced::{Alignment, Length};
use cosmic::{Apply, theme, widget};

use super::rail_mode;
use crate::menu::{self, Item, choice, item};
use crate::model::{Element, Label, Message, Model, Task, edit};
use crate::{list, look};
use cosmiczap_core::app::UnreadRow;
use cosmiczap_core::i18n::{gettext, ngettext};
use cosmiczap_core::model::ChatActivity;
use cosmiczap_core::model::{Action, Chat, ChatFilter, ChatKind, Dialog, PreviewKind};
use cosmiczap_core::settings::NotificationSound;
use cosmiczap_core::{audio, blocking, markup, target, util};

pub const ROW: f32 = 68.0;
const COMPACT_ROW: f32 = 48.0;
const LIST: &str = "chat-list";
const COMPACT: &str = "chat-rail";
const SEARCH: &str = "chat-search";

pub fn view(model: &Model) -> Element<'_> {
    widget::column::with_children(vec![header(model), body(model)])
        .height(Length::Fill)
        .into()
}

/// One line that ends in an ellipsis where it does not fit.
pub fn line<'a>(text: widget::Text<'a, cosmic::Theme>) -> widget::Text<'a, cosmic::Theme> {
    text.wrapping(cosmic::iced::widget::text::Wrapping::None)
        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
}

fn header(model: &Model) -> Element<'_> {
    let app = &model.app;
    let back = |label: String, action: Action| {
        look::icon_button("go-previous-symbolic", label, Some(Message::Do(action)))
    };
    let title = |text: String| line(widget::text::title4(text)).width(Length::Fill).into();
    let mut row: Vec<Element<'_>> = Vec::new();
    if app.show_all_unread {
        row.push(back(
            model.tr("Back to chats"),
            Action::ShowAllUnread(false),
        ));
        row.push(title(model.tr("Unread in every account")));
    } else if app.show_starred {
        row.push(back(model.tr("Back to chats"), Action::ToggleStarred));
        row.push(title(model.tr("Starred messages")));
    } else if app.locked_folder_open() {
        row.push(back(model.tr("Back to chats"), Action::CloseLockedFolder));
        row.push(title(model.tr("Locked chats")));
    } else {
        if app.show_archived {
            row.push(back(model.tr("Back to chats"), Action::ShowArchived(false)));
            row.push(title(model.tr("Archived")));
        } else {
            row.push(title(model.tr("Chats")));
        }
        row.push(look::icon_button(
            "list-add-symbolic",
            model.tr("New chat (Ctrl+N)"),
            Some(Message::Do(Action::ShowDialog(Dialog::NewChat))),
        ));
    }
    let mut column = widget::column::with_capacity(4)
        .push(
            widget::row::with_children(row)
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .spacing(8)
        .padding([8, 12]);
    if app.show_starred || app.show_all_unread {
        return column.into();
    }
    column = column.push(
        widget::search_input(model.tr("Search"), app.search.as_str())
            .id(widget::Id::new(SEARCH))
            .on_input(|text| Message::Do(Action::Search(text)))
            .clears(&app.search, Message::Do(Action::Search(String::new())))
            .on_submit(|_| edit("open search result", submit_search))
            .width(Length::Fill),
    );
    if app.locked_folder_open() || app.search.trim().is_empty() {
        column = column.push(filters(model));
        column = column.push_maybe(labels(model));
    }
    column.into()
}

fn chip<'a>(label: String, count: usize, selected: bool, press: impl Into<Message>) -> Element<'a> {
    let mut row = widget::row::with_capacity(2)
        .push(widget::text::body(label.clone()))
        .spacing(6)
        .align_y(Alignment::Center);
    if count > 0 {
        row = row.push(widget::text::caption_heading(count.to_string()));
    }
    widget::button::custom(row)
        .padding([4, 12])
        .class(if selected {
            theme::Button::Suggested
        } else {
            theme::Button::Standard
        })
        .name(if count > 0 {
            format!("{label}, {count}")
        } else {
            label
        })
        .on_press(press.into())
        .into()
}

fn chip_row<'a>(chips: Vec<Element<'a>>) -> Element<'a> {
    widget::row::with_children(chips)
        .spacing(4)
        .apply(widget::scrollable::horizontal)
        .direction(cosmic::iced::widget::scrollable::Direction::Horizontal(
            cosmic::iced::widget::scrollable::Scrollbar::hidden(),
        ))
        .width(Length::Fill)
        .into()
}

fn filters(model: &Model) -> Element<'_> {
    let app = &model.app;
    let chips = ChatFilter::EVERY.iter().map(|&filter| {
        let selected = !app.locked_folder_open()
            && !app.show_archived
            && app.label_filter.is_none()
            && app.chat_filter == filter;
        let count = match filter {
            ChatFilter::All => 0,
            _ => app.unread_chats(filter),
        };
        // A second click on the active chip returns to every chat.
        let next = if selected { ChatFilter::All } else { filter };
        let chip = chip(
            filter.label(app.locale).into_owned(),
            count,
            selected,
            Action::SetChatFilter(next),
        );
        if filter != ChatFilter::Channels {
            return chip;
        }
        let now = util::now();
        let muted = app
            .chats
            .iter()
            .filter(|chat| chat.is_channel())
            .all(|chat| chat.muted(now));
        let (icon, label) = if muted {
            (
                "audio-volume-high-symbolic",
                model.tr("Unmute all channels"),
            )
        } else {
            ("audio-volume-muted-symbolic", model.tr("Mute all channels"))
        };
        menu::context(
            chip,
            vec![item(label, icon, Action::MuteAllChannels(!muted))],
        )
    });
    chip_row(chips.collect())
}

fn labels(model: &Model) -> Option<Element<'_>> {
    let app = &model.app;
    if app.labels.is_empty() {
        return None;
    }
    let chips = app.labels.iter().map(|label| {
        let selected = app.label_filter.as_ref() == Some(&label.id);
        chip(
            label.name.clone(),
            app.label_unread(&label.id),
            selected,
            Action::SelectLabel((!selected).then(|| label.id.clone())),
        )
    });
    let manage = look::icon_button(
        "list-add-symbolic",
        model.tr("Manage labels"),
        Some(Message::Do(Action::ShowDialog(Dialog::Labels))),
    );
    Some(chip_row(chips.chain([manage]).collect()))
}

fn body(model: &Model) -> Element<'_> {
    let app = &model.app;
    if app.show_all_unread {
        return all_unread(model);
    }
    if !app.locked_folder_open() && app.secret_code_matched() {
        // The secret code hides every other result until the folder opens.
        return action_row(
            "changes-allow-symbolic",
            format!("{} ({})", model.tr("Locked chats"), app.locked_count()),
            Message::Do(Action::OpenLockedFolder),
        );
    }
    if !app.locked_folder_open() {
        if app.show_starred {
            return starred(model);
        }
        if !app.search.trim().is_empty() {
            return results(model);
        }
    }
    let order = app.visible_chat_indices();
    if order.is_empty() {
        let (title, line) = nothing(model);
        return look::empty("chat-symbolic", title, line);
    }
    let total = order.len();
    list::view(model, LIST, ROW, total, move |at| {
        row(model, &app.chats[order[at]])
    })
}

fn nothing(model: &Model) -> (String, String) {
    let app = &model.app;
    if app.locked_folder_open() {
        return (
            model.tr("No locked chats"),
            model.tr("Lock a chat from its context menu to hide it here."),
        );
    }
    if app.show_archived {
        return (
            model.tr("Nothing archived"),
            model.tr("Archived chats appear here."),
        );
    }
    if app.chat_filter != ChatFilter::All {
        let title = match app.chat_filter {
            ChatFilter::Unread => model.tr("No unread chats"),
            ChatFilter::Private => model.tr("No private chats"),
            ChatFilter::Channels => model.tr("No channels"),
            ChatFilter::Favorites => model.tr("No favorites yet"),
            _ => model.tr("No groups"),
        };
        return (title, model.tr("Choose All to see every chat."));
    }
    if app.syncing {
        (
            model.tr("Loading your chats"),
            model.tr("Receiving history from your phone."),
        )
    } else {
        (
            model.tr("No chats yet"),
            model.tr("Use New chat to message a contact or yourself."),
        )
    }
}

/// What a row shows, whichever list it is in.
struct Row<'a> {
    avatar: Element<'a>,
    title: String,
    stamp: String,
    preview: Element<'a>,
    marks: Vec<Element<'a>>,
    selected: bool,
    strong: bool,
    spoken: String,
}

impl<'a> Row<'a> {
    fn button(self, press: Message) -> Element<'a> {
        let title = if self.strong {
            widget::text::heading(self.title)
        } else {
            widget::text::body(self.title)
        };
        let head = widget::row::with_children(vec![
            line(title).width(Length::Fill).into(),
            look::hint(self.stamp).into(),
        ])
        .spacing(8)
        .align_y(Alignment::Center);
        let mut foot = widget::row::with_capacity(self.marks.len() + 1)
            .push(widget::container(self.preview).width(Length::Fill))
            .spacing(6)
            .align_y(Alignment::Center);
        foot = foot.extend(self.marks);
        let text = widget::column::with_children(vec![head.into(), foot.into()])
            .spacing(4)
            .width(Length::Fill);
        widget::row::with_children(vec![self.avatar, text.into()])
            .spacing(12)
            .align_y(Alignment::Center)
            .apply(widget::button::custom)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([6, 12])
            .selected(self.selected)
            .class(theme::Button::ListItem([8.0; 4]))
            .name(self.spoken)
            .on_press(press)
            .into()
    }
}

/// What a chat has to say on its unread state, in words and in marks.
fn announcement(model: &Model, title: &str, chat: &Chat) -> String {
    if !chat.looks_unread() {
        return title.to_owned();
    }
    let locale = model.app.locale;
    let count = chat.unread;
    let state = if chat.marked_unread && count == 0 {
        gettext(locale, "unread").into_owned()
    } else if chat.unread_mention.is_some() {
        ngettext(
            locale,
            "{} unread message, mentioned you",
            "{} unread messages, mentioned you",
            count,
        )
        .replace("{}", &count.to_string())
    } else {
        ngettext(locale, "{} unread message", "{} unread messages", count)
            .replace("{}", &count.to_string())
    };
    format!("{title}, {state}")
}

fn unread_marks<'a>(count: u32, marked: bool, mention: bool, muted: bool) -> Vec<Element<'a>> {
    let mut marks = Vec::new();
    if mention {
        marks.push(look::accent_text("@").into());
    }
    if count > 0 {
        marks.push(look::badge(count, muted));
    } else if marked {
        marks.push(look::dot(muted));
    }
    marks
}

fn row<'a>(model: &'a Model, chat: &'a Chat) -> Element<'a> {
    let app = &model.app;
    let title = app.chat_title(chat);
    let searching = !app.search.trim().is_empty();
    let selected = app
        .search_selected
        .as_ref()
        .filter(|_| searching)
        .or(app.open_chat.as_ref())
        == Some(&chat.id);
    let muted = chat.muted(util::now());
    let unread = chat.looks_unread();
    let mut marks = Vec::new();
    if let Some((name, _)) = cosmiczap_core::ui::communities::chat_badge(app, chat) {
        marks.push(line(look::hint(name)).into());
    }
    if muted {
        marks.push(look::symbol("audio-volume-muted-symbolic", 14));
    }
    if chat.pinned {
        marks.push(look::symbol("view-pin-symbolic", 14));
    }
    // A mention calls even in a muted chat, as on WhatsApp.
    marks.extend(unread_marks(
        chat.unread,
        chat.marked_unread,
        chat.unread > 0 && chat.unread_mention.is_some(),
        muted,
    ));
    let row = Row {
        avatar: chat_avatar(model, chat, &title, 48.0),
        spoken: announcement(model, &title, chat),
        title,
        stamp: if chat.last_activity > 0 {
            util::chat_stamp(app.locale, chat.last_activity)
        } else {
            String::new()
        },
        preview: preview(model, chat),
        marks,
        selected,
        strong: unread,
    };
    let mut press = vec![Message::Do(Action::OpenChat(chat.id.clone()))];
    // A chat opened from the unread filter stays in it while it is open.
    if !app.show_archived && !searching {
        press.push(Message::Do(Action::KeepUnread(chat.id.clone())));
    }
    menu::context(row.button(Message::Batch(press)), chat_menu(model, chat))
}

/// A chat's picture, with a clock where messages disappear.
fn chat_avatar<'a>(model: &'a Model, chat: &Chat, title: &str, size: f32) -> Element<'a> {
    let avatar = look::avatar(model.avatar(&chat.id), title, size);
    if chat.disappearing_timer().is_none() {
        return avatar;
    }
    cosmic::iced::widget::stack(vec![
        avatar,
        widget::container(look::symbol("alarm-symbolic", 14))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .align_x(Alignment::End)
            .align_y(Alignment::End)
            .into(),
    ])
    .into()
}

pub fn preview_icon(kind: PreviewKind) -> &'static str {
    match kind {
        PreviewKind::MissedCall => "call-missed-symbolic",
        PreviewKind::Call => "call-start-symbolic",
        PreviewKind::Photo => "image-x-generic-symbolic",
        PreviewKind::Video => "video-x-generic-symbolic",
        PreviewKind::Gif => "image-x-generic-symbolic",
        PreviewKind::Voice => "audio-input-microphone-symbolic",
        PreviewKind::Audio => "audio-x-generic-symbolic",
        PreviewKind::Document => "text-x-generic-symbolic",
        PreviewKind::Sticker => "face-smile-symbolic",
        PreviewKind::Location => "mark-location-symbolic",
        PreviewKind::Contact => "avatar-default-symbolic",
        PreviewKind::Poll => "view-list-symbolic",
        PreviewKind::ViewOnce => "view-reveal-symbolic",
        PreviewKind::Deleted => "action-unavailable-symbolic",
        PreviewKind::PhoneOnly => "phone-symbolic",
    }
}

/// The words of a preview on one line.
fn joined(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn preview<'a>(model: &'a Model, chat: &'a Chat) -> Element<'a> {
    let app = &model.app;
    let typing = app.typing_in(&chat.id);
    if let Some((_, name, activity)) = typing.first() {
        let name = name.trim_start_matches('~');
        let recording = *activity == ChatActivity::RecordingAudio;
        let text = match (chat.is_group(), recording) {
            (true, true) => model
                .tr("{name} is recording audio…")
                .replace("{name}", name),
            (true, false) => model.tr("{name} is typing…").replace("{name}", name),
            (false, true) => model.tr("recording audio…"),
            (false, false) => model.tr("typing…"),
        };
        return line(look::accent_text(text)).into();
    }
    if let Some(draft) = app.draft_preview(&chat.id) {
        return widget::row::with_children(vec![
            look::accent_text(model.tr("Draft:")).into(),
            line(look::hint(joined(&draft))).into(),
        ])
        .spacing(4)
        .into();
    }
    let Some(last) = &chat.last else {
        return widget::space().into();
    };
    let kind = last.preview_kind();
    let call = matches!(kind, Some(PreviewKind::MissedCall | PreviewKind::Call));
    let mut row = widget::row::with_capacity(4)
        .spacing(4)
        .align_y(Alignment::Center);
    let mut words = String::new();
    if last.from_me && !call {
        let status = cosmiczap_core::ui::conversation::display_delivery(
            last.status,
            last.from_me,
            chat.kind,
            app.account_receipts_off,
        );
        row = row.push(look::ticks(status));
    } else if !last.from_me && chat.is_group() {
        let sender = app.display_name_or(&last.sender, last.sender_name.as_deref());
        words = format!("{}: ", app.short_name(&last.sender, &sender));
    }
    if let Some(kind) = kind {
        row = row.push(look::symbol(preview_icon(kind), 14));
    }
    let text = markup::plain(
        &app.resolve_mention_tokens(&last.preview_text_in(app.locale)),
        &[],
    );
    words.push_str(&joined(&text));
    let shown = line(look::hint(words)).width(Length::Fill);
    row = row.push(if last.full.trim_end() == last.summary {
        Element::from(shown)
    } else {
        let full = markup::plain(&app.resolve_mention_tokens(&last.full_in(app.locale)), &[]);
        // A preview, not a page: the chat is one click away.
        let full: String = full.chars().take(600).collect();
        widget::tooltip(
            shown,
            widget::container(widget::text::body(full)).max_width(420.0),
            widget::tooltip::Position::Bottom,
        )
        .into()
    });
    row.into()
}

pub fn chat_menu(model: &Model, chat: &Chat) -> Vec<Item> {
    let app = &model.app;
    let id = &chat.id;
    let mut items = Vec::with_capacity(20);
    items.push(if chat.looks_unread() {
        item(
            model.tr("Mark as read"),
            "mail-read-symbolic",
            Action::MarkRead(id.clone()),
        )
    } else {
        item(
            model.tr("Mark as unread"),
            "mail-unread-symbolic",
            Action::MarkUnread(id.clone()),
        )
    });
    items.push(item(
        if chat.pinned {
            model.tr("Unpin")
        } else {
            model.tr("Pin to top")
        },
        "view-pin-symbolic",
        Action::SetPinned(id.clone(), !chat.pinned),
    ));
    if !chat.is_channel() {
        items.push(item(
            if chat.favorite {
                model.tr("Remove from favorites")
            } else {
                model.tr("Add to favorites")
            },
            "emblem-favorite-symbolic",
            Action::SetFavorite(id.clone(), !chat.favorite),
        ));
    }
    items.push(item(
        if chat.archived {
            model.tr("Unarchive")
        } else {
            model.tr("Archive")
        },
        "folder-symbolic",
        Action::SetArchived(id.clone(), !chat.archived),
    ));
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
    items.push(mute(model, chat));
    items.push(sounds(model, chat));
    items.push(speeds(model, chat));
    items.push(label_menu(model, chat));
    items.push(if chat.locked {
        item(
            model.tr("Unlock chat"),
            "changes-allow-symbolic",
            Action::SetLocked(id.clone(), false),
        )
    } else {
        item(
            model.tr("Lock chat"),
            "changes-prevent-symbolic",
            Action::ShowDialog(Dialog::ConfirmLockChat(id.clone())),
        )
    });
    items.push(Item::Divider);
    if let Some(phone) = chat.phone() {
        items.push(item(
            model.tr("Copy number"),
            "edit-copy-symbolic",
            Action::CopyText(format!("+{phone}")),
        ));
    }
    items.push(item(
        model.tr("Info"),
        "help-about-symbolic",
        // The panel sits beside the conversation, so the chat opens first.
        Message::Batch(vec![
            Message::Do(Action::OpenChat(id.clone())),
            Message::Do(Action::OpenInfo(id.clone())),
        ]),
    ));
    items.extend(block(model, id));
    // Clearing and deleting reach WhatsApp and need a connection.
    let connected = app.is_connected();
    for (label, icon, dialog) in [
        (
            model.tr("Clear chat"),
            "edit-clear-all-symbolic",
            Dialog::ConfirmClearChat(id.clone()),
        ),
        (
            model.tr("Delete chat"),
            "user-trash-symbolic",
            Dialog::ConfirmDeleteChat(id.clone()),
        ),
    ] {
        items.push(if connected {
            item(label, icon, Action::ShowDialog(dialog))
        } else {
            menu::disabled(label, icon)
        });
    }
    items
}

/// Block or unblock, for a person who can be.
pub fn block(model: &Model, chat: &str) -> Option<Item> {
    let app = &model.app;
    if !blocking::eligible(chat, app.me.as_deref(), app.me_lid.as_deref()) {
        return None;
    }
    let label = cosmiczap_core::ui::blocking::label(app, chat);
    let icon = "action-unavailable-symbolic";
    Some(if app.is_connected() && app.blocklist.editable() {
        item(
            label,
            icon,
            cosmiczap_core::ui::blocking::confirm(chat, !app.blocklist.contains(chat), false),
        )
    } else {
        menu::disabled(label, icon)
    })
}

fn mute(model: &Model, chat: &Chat) -> Item {
    let now = util::now();
    let set = |until| Action::SetMuted(chat.id.clone(), until);
    if chat.muted(now) {
        return item(model.tr("Unmute"), "audio-volume-high-symbolic", set(None));
    }
    let icon = "audio-volume-muted-symbolic";
    Item::Folder(
        model.tr("Mute"),
        vec![
            item(model.tr("8 hours"), icon, set(Some(now + 8 * 3600))),
            item(model.tr("1 week"), icon, set(Some(now + 7 * 86_400))),
            item(model.tr("Always"), icon, set(Some(0))),
        ],
    )
}

fn sounds(model: &Model, chat: &Chat) -> Item {
    let current = &chat.notification_sound;
    let mut items: Vec<Item> = [
        (None, model.tr("Default")),
        (Some(NotificationSound::Receive), "Pidgin".to_owned()),
        (Some(NotificationSound::Alert), "Pidgin alert".to_owned()),
        (Some(NotificationSound::System), model.tr("System sound")),
        (Some(NotificationSound::None), model.tr("No sound")),
    ]
    .into_iter()
    .map(|(sound, label)| {
        choice(
            label,
            *current == sound,
            Action::SetChatSound {
                chat: chat.id.clone(),
                sound,
            },
        )
    })
    .collect();
    if let Some(NotificationSound::Custom(path)) = current {
        let name = path.file_name().map_or_else(
            || model.tr("Custom"),
            |name| name.to_string_lossy().into_owned(),
        );
        items.push(choice(name, true, Message::None));
    }
    items.push(choice(
        model.tr("Choose a file…"),
        false,
        Action::PickChatSound(chat.id.clone()),
    ));
    Item::Folder(model.tr("Notification sound"), items)
}

fn speeds(model: &Model, chat: &Chat) -> Item {
    let default = model
        .tr("Default ({})")
        .replace("{}", &audio::speed_label(model.app.settings.voice_speed));
    let items = std::iter::once((None, default))
        .chain(
            audio::SPEEDS
                .into_iter()
                .map(|speed| (Some(speed), audio::speed_label(speed))),
        )
        .map(|(speed, label)| {
            choice(
                label,
                chat.voice_speed == speed,
                Action::SetChatVoiceSpeed {
                    chat: chat.id.clone(),
                    speed,
                },
            )
        })
        .collect();
    Item::Folder(model.tr("Voice message speed"), items)
}

pub fn label_menu(model: &Model, chat: &Chat) -> Item {
    let app = &model.app;
    let mut items: Vec<Item> = app
        .labels
        .iter()
        .map(|label| {
            let worn = app.chat_wears(chat, &label.id);
            let mut next = chat.labels.clone();
            if worn {
                next.retain(|worn| *worn != label.id);
            } else {
                next.push(label.id.clone());
            }
            choice(
                label.name.clone(),
                worn,
                Action::SetChatLabels {
                    chat: chat.id.clone(),
                    labels: next,
                },
            )
        })
        .collect();
    if !items.is_empty() {
        items.push(Item::Divider);
    }
    items.push(item(
        model.tr("Manage labels…"),
        "edit-symbolic",
        Action::ShowDialog(Dialog::Labels),
    ));
    Item::Folder(model.tr("Labels"), items)
}

fn all_unread(model: &Model) -> Element<'_> {
    let rows = &model.app.all_unread;
    if rows.is_empty() {
        return look::empty(
            "mail-read-symbolic",
            model.tr("No unread chats"),
            model.tr("New messages from every account appear here."),
        );
    }
    list::view(model, "all-unread-list", ROW, rows.len(), move |at| {
        unread_row(model, &rows[at])
    })
}

fn unread_row<'a>(model: &'a Model, row: &'a UnreadRow) -> Element<'a> {
    let avatar = cosmic::iced::widget::stack(vec![
        look::avatar(row.picture.as_deref(), &row.title, 48.0),
        widget::container(look::avatar(
            row.account_picture.as_deref(),
            &row.account_name,
            20.0,
        ))
        .width(Length::Fixed(48.0))
        .height(Length::Fixed(48.0))
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .into(),
    ]);
    let mut marks = Vec::new();
    if row.muted {
        marks.push(look::symbol("audio-volume-muted-symbolic", 14));
    }
    marks.extend(unread_marks(
        row.unread,
        row.marked_unread,
        row.mention,
        row.muted,
    ));
    Row {
        avatar: avatar.into(),
        title: row.title.clone(),
        stamp: util::chat_stamp(model.app.locale, row.last_activity),
        // The account first, so it reads without the picture.
        preview: widget::row::with_children(vec![
            look::accent_text(row.account_name.as_str()).into(),
            line(look::hint(format!("· {}", row.preview))).into(),
        ])
        .spacing(4)
        .into(),
        marks,
        selected: row.open,
        strong: true,
        spoken: format!("{}, {}", row.title, row.account_name),
    }
    .button(Message::Do(Action::OpenUnreadIn {
        account: row.account.clone(),
        chat: row.chat.clone(),
    }))
}

fn starred(model: &Model) -> Element<'_> {
    let app = &model.app;
    let rows = app
        .starred
        .iter()
        .filter(|entry| {
            !app.chat(&entry.message.chat)
                .is_some_and(|chat| chat.locked)
        })
        .map(|entry| message_row(model, &entry.message, true))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return look::empty(
            "starred-symbolic",
            model.tr("No starred messages"),
            model.tr("Right-click a message and choose Star to keep it here."),
        );
    }
    widget::scrollable(widget::column::with_children(rows))
        .height(Length::Fill)
        .into()
}

/// A message found by a search or kept with a star.
fn message_row<'a>(
    model: &'a Model,
    message: &'a cosmiczap_core::model::Message,
    star: bool,
) -> Element<'a> {
    let app = &model.app;
    let title = app.chat_title_of(&message.chat);
    let words = app.preview_line(&message.summary_in(app.locale), message);
    let words = if message.from_me {
        format!("{}: {}", model.tr("You"), joined(&words))
    } else if ChatKind::from_id(&message.chat) == ChatKind::Group {
        let sender = app.display_name_or(&message.sender, message.sender_name.as_deref());
        let first = app.short_name(&message.sender, &sender);
        format!("{first}: {}", joined(&words))
    } else {
        joined(&words)
    };
    let row = Row {
        avatar: look::avatar(model.avatar(&message.chat), &title, 48.0),
        spoken: format!("{title}, {words}"),
        title,
        stamp: if star {
            util::moment_stamp(app.locale, message.timestamp)
        } else {
            util::chat_stamp(app.locale, message.timestamp)
        },
        preview: line(look::hint(words)).into(),
        marks: Vec::new(),
        selected: false,
        strong: false,
    }
    .button(Message::Do(Action::OpenMessage {
        chat: message.chat.clone(),
        message: message.id.clone(),
    }));
    let row = widget::container(row).height(Length::Fixed(ROW));
    if star {
        menu::context(row, super::message::menu(model, message))
    } else {
        row.into()
    }
}

/// A row that starts something, as New group does.
pub fn action_row<'a>(
    icon: &'static str,
    label: impl Into<Label<'a>> + 'a,
    press: Message,
) -> Element<'a> {
    let label = label.into();
    widget::row::with_children(vec![
        widget::container(look::symbol(icon, 20))
            .center(Length::Fixed(48.0))
            .into(),
        line(widget::text::body(label.clone()))
            .width(Length::Fill)
            .into(),
    ])
    .spacing(12)
    .align_y(Alignment::Center)
    .apply(widget::button::custom)
    .width(Length::Fill)
    .padding([6, 12])
    .class(theme::Button::ListItem([8.0; 4]))
    .name(label)
    .on_press(press)
    .into()
}

/// A person's row: picture, name and a line such as their number.
pub fn person_row<'a>(
    model: &'a Model,
    id: &str,
    name: String,
    detail: Option<String>,
    selected: bool,
    press: Message,
) -> Element<'a> {
    let detail = detail.unwrap_or_default();
    widget::container(
        Row {
            avatar: look::avatar(model.avatar(id), &name, 48.0),
            spoken: if detail.is_empty() {
                name.clone()
            } else {
                format!("{name}, {detail}")
            },
            title: name,
            stamp: String::new(),
            preview: line(look::hint(detail)).into(),
            marks: Vec::new(),
            selected,
            strong: false,
        }
        .button(press),
    )
    .height(Length::Fixed(ROW))
    .into()
}

pub fn contact_row<'a>(model: &'a Model, id: &str, selected: bool) -> Element<'a> {
    let name = model.app.display_name(id);
    let detail = cosmiczap_core::model::phone_of(id).map(util::phone);
    let press = Message::Do(Action::StartChat {
        id: id.to_owned(),
        name: name.clone(),
        dismiss_dialog: true,
    });
    person_row(model, id, name, detail, selected, press)
}

/// The chat with ourselves.
pub fn self_row(model: &Model) -> Option<Element<'_>> {
    let me = model.app.me.as_deref()?;
    Some(person_row(
        model,
        me,
        model.app.self_title(),
        Some(model.tr("Message yourself")),
        false,
        Message::Do(Action::MessageYourself),
    ))
}

/// The chat link pasted into the search field. The locked folder's field
/// takes its secret code and its own chats, never a link.
fn pasted_link(model: &Model) -> Option<target::Request> {
    let app = &model.app;
    if app.locked_folder || app.secret_code_matched() {
        return None;
    }
    target::parse_link(&app.search)
}

pub fn link_row<'a>(model: &Model, request: &target::Request) -> Element<'a> {
    let label = model
        .tr("Open chat with {number}")
        .replace("{number}", &request.display_name());
    let request = request.clone();
    action_row(
        "chat-symbolic",
        label,
        edit("open link", move |model| open_link(model, request.clone())),
    )
}

/// Opens the chat a link names, its text unsent in the composer.
pub fn open_link(model: &mut Model, request: target::Request) {
    let app = &mut model.app;
    let name = app.display_name(&request.chat);
    app.actions.push(Action::Search(String::new()));
    app.actions.push(Action::StartChat {
        id: request.chat.clone(),
        name,
        dismiss_dialog: true,
    });
    if let Some(text) = request.text {
        app.actions.push(Action::PrefillComposer {
            chat: request.chat,
            text,
        });
    }
}

fn results(model: &Model) -> Element<'_> {
    let app = &model.app;
    let order = app.visible_chat_indices();
    let contacts = app.matching_contacts();
    let needle = util::search_key(app.search.trim());
    let offer_self = !needle.is_empty()
        && app.offers_self(&needle)
        && !order
            .iter()
            .any(|&at| app.me.as_deref() == Some(app.chats[at].id.as_str()));
    let mut column = widget::column::with_capacity(16);
    let mut empty = true;
    let section =
        |label: String| widget::container(look::accent_text(label)).padding([10, 16, 4, 16]);
    if let Some(request) = pasted_link(model) {
        column = column.push(link_row(model, &request));
        empty = false;
    }
    if !order.is_empty() {
        column = column.push(section(model.tr("Chats")));
        // One letter matches most chats; the rest are a letter away.
        column = column.extend(order.iter().take(MOST_RESULTS).map(|&at| {
            widget::container(row(model, &app.chats[at]))
                .height(Length::Fixed(ROW))
                .into()
        }));
        empty = false;
    }
    if !app.search_hits.is_empty() {
        column = column.push(section(model.tr("Messages")));
        column = column.extend(
            app.search_hits
                .iter()
                .map(|hit| message_row(model, hit, false)),
        );
        empty = false;
    }
    if !contacts.is_empty() || offer_self {
        column = column.push(section(model.tr("Contacts")));
        if offer_self {
            column = column.push_maybe(self_row(model));
        }
        column = column.extend(
            contacts
                .iter()
                .take(MOST_RESULTS)
                .map(|contact| contact_row(model, &contact.id, false)),
        );
        empty = false;
    }
    if empty {
        return look::empty(
            "system-search-symbolic",
            model.tr("No results"),
            model.tr("Try another name, number, or message text."),
        );
    }
    widget::scrollable(column).height(Length::Fill).into()
}

const MOST_RESULTS: usize = 60;

/// Opens the chat a search picked: the arrows' choice, else a pasted link,
/// else the first result.
fn submit_search(model: &mut Model) {
    if model.app.search.trim().is_empty()
        || model.app.locked_folder_open()
        || model.app.secret_code_matched()
    {
        return;
    }
    if model.app.search_selected.is_none()
        && let Some(request) = pasted_link(model)
    {
        open_link(model, request);
        return;
    }
    let first = model
        .app
        .visible_chats()
        .first()
        .map(|chat| chat.id.clone());
    if let Some(chat) = model.app.search_selected.clone().or(first) {
        model.app.actions.push(Action::Search(String::new()));
        model.app.actions.push(Action::OpenChat(chat));
    }
}

/// Walks the results while the search field keeps the keyboard.
pub fn key(model: &mut Model, key: &Key) -> bool {
    let step = match key {
        Key::Named(Named::ArrowDown) => 1,
        Key::Named(Named::ArrowUp) => -1,
        _ => return false,
    };
    let app = &mut model.app;
    if app.search.trim().is_empty() || app.locked_folder_open() || app.secret_code_matched() {
        return false;
    }
    let chats: Vec<_> = app
        .visible_chats()
        .iter()
        .take(MOST_RESULTS)
        .map(|chat| chat.id.clone())
        .collect();
    let at = app
        .search_selected
        .as_ref()
        .and_then(|selected| chats.iter().position(|chat| chat == selected));
    let next = match (at, step) {
        (None, 1) => Some(0),
        (None, _) => None,
        (Some(at), step) => Some(
            at.saturating_add_signed(step)
                .min(chats.len().saturating_sub(1)),
        ),
    };
    app.search_selected = next.and_then(|at| chats.get(at).cloned());
    true
}

/// The pictures of the chats in the rail while the list is hidden.
pub fn compact(model: &Model) -> Element<'_> {
    let app = &model.app;
    if !app.locked_folder_open() && app.secret_code_matched() {
        return look::icon_button(
            "changes-allow-symbolic",
            model.tr("Locked chats"),
            Some(Message::Do(Action::OpenLockedFolder)),
        );
    }
    let order = app.visible_chat_indices();
    let total = order.len();
    list::view(model, COMPACT, COMPACT_ROW, total, move |at| {
        let chat = &app.chats[order[at]];
        let title = app.chat_title(chat);
        let mut face = vec![chat_avatar(model, chat, &title, 36.0)];
        if chat.looks_unread() {
            let marks = unread_marks(
                chat.unread,
                chat.marked_unread,
                false,
                chat.muted(util::now()),
            );
            face.push(
                widget::row::with_children(marks)
                    .apply(widget::container)
                    .width(Length::Fixed(40.0))
                    .align_x(Alignment::End)
                    .into(),
            );
        }
        let mut press = vec![Message::Do(Action::OpenChat(chat.id.clone()))];
        if !app.locked_folder_open() && !app.show_archived {
            press.push(Message::Do(Action::KeepUnread(chat.id.clone())));
        }
        let button = widget::button::custom(cosmic::iced::widget::stack(face))
            .padding(2)
            .selected(app.open_chat.as_ref() == Some(&chat.id))
            .class(theme::Button::Icon)
            .name(announcement(model, &title, chat))
            .on_press(Message::Batch(press));
        widget::tooltip(
            button,
            widget::text::caption(title),
            widget::tooltip::Position::Right,
        )
        .apply(widget::container)
        .center_x(Length::Fill)
        .into()
    })
}

pub fn settle(model: &mut Model) -> Task {
    let mut tasks = Vec::new();
    let (name, row) = if rail_mode(model) {
        (COMPACT, COMPACT_ROW)
    } else {
        (LIST, ROW)
    };
    if model.app.focus_search && !rail_mode(model) {
        model.app.focus_search = false;
        tasks.push(widget::text_input::focus(widget::Id::new(SEARCH)));
    }
    let offset = model
        .scrolled
        .get(name)
        .map_or(0.0, |scrolled| scrolled.offset);
    // A reader further down keeps their place when a send reorders the list.
    if std::mem::take(&mut model.app.scroll_chats_to_top) && offset > 0.0 && offset <= row {
        tasks.push(list::to(model, name, 0.0));
    }
    if let Some(target) = model.app.scroll_chat_into_view.take() {
        let at = model
            .app
            .visible_chat_indices()
            .iter()
            .position(|&at| model.app.chats[at].id == target);
        if let Some(at) = at {
            tasks.push(list::reveal(model, name, row, at));
        }
    }
    Task::batch(tasks)
}
