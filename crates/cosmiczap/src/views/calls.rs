//! Call history and the contact picker share the Calls sidebar.

use cosmic::iced::{Alignment, Length};
use cosmic::{theme, widget};
use cosmiczap_core::model::{Action, CALL_LINK_CHAT, CallFilter, ChatKind, Dialog, Page};
use cosmiczap_core::ui::{
    calls::{self, Entry},
    dialogs::contact_choices,
};
use cosmiczap_core::{i18n::ngettext, util};

use crate::{
    look,
    model::{Element, Message, Model, Task, edit, edit_task},
};

const NEW_SEARCH: &str = "new-call-search";
const HISTORY_SEARCH: &str = "calls-search";

pub fn list(model: &Model) -> Element<'_> {
    let app = &model.app;
    let spacing = theme::spacing();
    let mut header = widget::row::with_capacity(3).align_y(Alignment::Center);
    if app.new_call {
        header = header.push(look::icon_button(
            "go-previous-symbolic",
            model.tr("Back to the calls"),
            Message::Do(Action::ShowNewCall(false)),
        ));
    }
    header = header.push(
        widget::text::title3(model.tr(if app.new_call { "New call" } else { "Calls" }))
            .width(Length::Fill),
    );
    if !app.new_call {
        if calls::has_visible_calls(app) {
            header = header.push(look::icon_button(
                "user-trash-symbolic",
                model.tr("Clear call history"),
                Message::Do(Action::ShowDialog(Dialog::ConfirmClearCallLog(
                    app.account().id.clone(),
                ))),
            ));
        }
        header = header.push(look::icon_button(
            "call-start-symbolic",
            model.tr("New call"),
            open_picker(),
        ));
    }
    let search = widget::search_input(
        model.tr("Search name or number"),
        if app.new_call {
            &app.new_call_search
        } else {
            &app.calls_search
        },
    )
    .id(widget::Id::new(if app.new_call {
        NEW_SEARCH
    } else {
        HISTORY_SEARCH
    }))
    .on_input(move |text| {
        let picker = app.new_call;
        edit("call search", move |model| {
            if picker {
                model.app.new_call_search.clone_from(&text);
            } else {
                model.app.calls_search.clone_from(&text);
            }
        })
    });
    let mut column = widget::column::with_capacity(4).push(header).push(search);
    if !app.new_call {
        let filters = CallFilter::EVERY
            .into_iter()
            .map(|filter| {
                let selected = filter == app.call_filter;
                widget::button::standard(filter.label(app.locale))
                    .class(if selected {
                        theme::Button::Suggested
                    } else {
                        theme::Button::Standard
                    })
                    .on_press(Message::Do(Action::SetCallFilter(if selected {
                        CallFilter::All
                    } else {
                        filter
                    })))
                    .into()
            })
            .collect::<Vec<_>>();
        column = column.push(widget::row::with_children(filters).spacing(spacing.space_xxs));
    }
    column
        .push(if app.new_call {
            people(model)
        } else {
            history(model)
        })
        .spacing(spacing.space_xxs)
        .padding(spacing.space_xs)
        .height(Length::Fill)
        .into()
}

fn open_picker() -> Message {
    Message::Batch(vec![
        Message::Do(Action::ShowNewCall(true)),
        edit_task("focus new call", |_| {
            widget::text_input::focus(widget::Id::new(NEW_SEARCH))
        }),
    ])
}

/// The core's window shortcut also targets the Calls sidebar.
pub(super) fn settle(model: &mut Model) -> Task {
    if model.app.page != Page::Calls || !model.app.focus_search {
        return Task::none();
    }
    model.app.focus_search = false;
    widget::text_input::focus(widget::Id::new(if model.app.new_call {
        NEW_SEARCH
    } else {
        HISTORY_SEARCH
    }))
}

fn visible(model: &Model) -> Vec<cosmiczap_core::model::Message> {
    model
        .app
        .call_log
        .iter()
        .filter(|message| {
            model
                .app
                .chat(&message.chat)
                .is_none_or(|chat| !chat.locked || model.app.locked_folder_open())
        })
        .cloned()
        .collect()
}

fn name(model: &Model, id: &str) -> String {
    if id == CALL_LINK_CHAT {
        model.tr("Call link")
    } else {
        model.app.display_name(id)
    }
}

fn history(model: &Model) -> Element<'_> {
    let app = &model.app;
    let log = visible(model);
    if log.is_empty() {
        let (title, body) = if app.call_log_loaded {
            (
                "No calls yet",
                "Calls from your phone's call log and the ones you make here appear here.",
            )
        } else {
            ("Loading…", "Reading this account's calls.")
        };
        return look::empty("call-start-symbolic", model.tr(title), model.tr(body));
    }
    let mut column = widget::column::with_capacity(log.len());
    let needle = util::search_key(app.calls_search.trim());
    let mut matching_filter = false;
    let mut matching_search = false;
    for group in calls::rows(&log) {
        let Some(message) = group.first() else {
            continue;
        };
        let Some(entry) = Entry::of(message) else {
            continue;
        };
        if app.call_filter == CallFilter::Missed && !entry.missed() {
            continue;
        }
        matching_filter = true;
        let label = name(model, &message.chat);
        if !util::search_key(&label).contains(&needle)
            && !cosmiczap_core::model::phone_of(&message.chat)
                .is_some_and(|phone| phone.contains(&needle))
        {
            continue;
        }
        matching_search = true;
        column = column.push(history_row(model, message, &entry, label, group.len()));
    }
    if !matching_filter {
        return look::empty(
            "call-missed-symbolic",
            model.tr("No missed calls"),
            model.tr("Choose All to see every call."),
        );
    }
    if !matching_search {
        column = column.push(look::hint(model.tr("No matching calls")));
    }
    widget::scrollable(column).height(Length::Fill).into()
}

fn history_row<'a>(
    model: &'a Model,
    message: &cosmiczap_core::model::Message,
    entry: &Entry,
    name: String,
    count: usize,
) -> Element<'a> {
    let link = message.chat == CALL_LINK_CHAT;
    let selected = model.app.call_picked()
        && model
            .app
            .picked_call
            .as_ref()
            .is_some_and(|(chat, id)| chat == &message.chat && id == &message.id);
    let avatar = if link {
        look::symbol("insert-link-symbolic", 32)
    } else {
        look::avatar(model.avatar(&message.chat), &name, 36.0)
    };
    let label = if count > 1 {
        format!("{name} ({count})")
    } else {
        name
    };
    let mut summary = vec![entry.title(model.app.locale)];
    summary.extend(entry.detail(model.app.locale));
    if let Some(count) = entry.participants {
        summary.push(
            ngettext(model.app.locale, "{} participant", "{} participants", count)
                .replace("{}", &count.to_string()),
        );
    }
    let spoken = format!(
        "{label}, {}, {}",
        summary.join(" · "),
        util::chat_stamp(model.app.locale, message.timestamp)
    );
    let title = if entry.missed() {
        widget::text::body(label).class(theme::Text::Custom(|theme| {
            cosmic::iced::widget::text::Style {
                color: Some(theme.cosmic().destructive_color().into()),
                ..Default::default()
            }
        }))
    } else {
        widget::text::body(label)
    };
    let details = widget::column::with_capacity(3)
        .push(title)
        .push(
            widget::row::with_children(vec![
                look::symbol(
                    if entry.missed() {
                        "call-missed-symbolic"
                    } else if entry.from_me {
                        "call-outgoing-symbolic"
                    } else {
                        "call-incoming-symbolic"
                    },
                    16,
                ),
                look::hint(summary.join(" · ")).into(),
            ])
            .spacing(theme::spacing().space_xxxs),
        )
        .push(look::hint(util::chat_stamp(
            model.app.locale,
            message.timestamp,
        )));
    let content = widget::row::with_children(vec![avatar, details.into()])
        .spacing(theme::spacing().space_xxs)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    let target: Element<'_> = if link {
        content.into()
    } else {
        widget::button::custom(content)
            .width(Length::Fill)
            .name(spoken)
            .selected(selected)
            .class(look::row_class())
            .on_press(Message::Do(Action::PickCall {
                chat: message.chat.clone(),
                message: message.id.clone(),
            }))
            .into()
    };
    let callback = !link
        && (!entry.group
            || (ChatKind::from_id(&message.chat) == ChatKind::Group
                && cosmiczap_core::calls::group_calls_enabled()));
    widget::row::with_capacity(2)
        .push(target)
        .push_maybe(callback.then(|| call_button(model, &message.chat, entry.video, None)))
        .align_y(Alignment::Center)
        .into()
}

fn call_button(model: &Model, id: &str, video: bool, name: Option<&str>) -> Element<'static> {
    let (icon, label, action) = if video {
        (
            "camera-video-symbolic",
            if name.is_some() {
                "Video call {name}"
            } else {
                "Video call"
            },
            Action::StartVideoCall(id.to_owned()),
        )
    } else {
        (
            "call-start-symbolic",
            if name.is_some() {
                "Voice call {name}"
            } else {
                "Voice call"
            },
            Action::StartCall(id.to_owned()),
        )
    };
    let label = model.tr(label).replace("{name}", name.unwrap_or_default());
    let message = if name.is_some() {
        Message::Batch(vec![action.into(), Message::Do(Action::ShowNewCall(false))])
    } else {
        action.into()
    };
    look::icon_button(icon, label, message)
}

fn people(model: &Model) -> Element<'_> {
    let app = &model.app;
    let needle = util::search_key(app.new_call_search.trim());
    let contacts = contact_choices(app, &needle);
    let mut column = widget::column::with_capacity(contacts.len());
    if needle.is_empty() {
        let frequent: Vec<_> = calls::frequent(&visible(model), app.me.as_deref())
            .into_iter()
            .filter(|id| !app.chat(id).is_some_and(|chat| chat.locked))
            .collect();
        if !frequent.is_empty() {
            column = column.push(widget::text::heading(model.tr("Frequently contacted")));
            for id in frequent {
                column = column.push(person(model, &id));
            }
        }
    }
    column = column.push(widget::text::heading(model.tr(if contacts.is_empty() {
        "No matching contacts"
    } else {
        "All contacts"
    })));
    for id in contacts {
        column = column.push(person(model, &id));
    }
    widget::scrollable(column.spacing(theme::spacing().space_xs))
        .height(Length::Fill)
        .into()
}

fn person(model: &Model, id: &str) -> Element<'static> {
    let name = model.app.display_name(id);
    let label = widget::column::with_capacity(2)
        .width(Length::Fill)
        .push(widget::text::body(name.clone()))
        .push_maybe(
            cosmiczap_core::model::phone_of(id).map(|phone| look::hint(util::phone(phone))),
        );
    widget::row::with_children(vec![
        look::avatar(model.avatar(id), &name, 36.0),
        label.into(),
        call_button(model, id, false, Some(&name)),
        call_button(model, id, true, Some(&name)),
    ])
    .spacing(theme::spacing().space_xxs)
    .align_y(Alignment::Center)
    .into()
}

pub fn view(model: &Model) -> Element<'_> {
    widget::container(
        widget::column::with_children(vec![
            widget::button::suggested(model.tr("Start call"))
                .on_press(open_picker())
                .into(),
            look::hint(
                model.tr(
                    "Call one person by voice or video, or choose a call in the list to see it.",
                ),
            )
            .into(),
        ])
        .align_x(Alignment::Center)
        .spacing(theme::spacing().space_s)
        .max_width(360),
    )
    .padding(theme::spacing().space_s)
    .center(Length::Fill)
    .into()
}
