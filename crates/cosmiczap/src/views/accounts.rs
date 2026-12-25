//! Account navigation and per-account notification controls.

use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmiczap_core::model::Action;

use crate::look;
use crate::model::{Element, Model, edit, toggle};

const MENU: &str = "accounts";

/// The active account's picture, which opens the account menu.
pub fn button(model: &Model) -> Element<'_> {
    switcher(model, None)
}

pub(super) fn switcher<'a>(model: &'a Model, label: Option<String>) -> Element<'a> {
    let app = &model.app;
    let account = app.account();
    let name = account.display_label(app.locale);
    let unread = app
        .accounts
        .iter()
        .any(|other| other.id != account.id && other.unread_chat_count() > 0);
    let trigger: Element<'_> = if let Some(label) = label {
        widget::button::standard(label)
            .on_press(toggle(MENU))
            .into()
    } else {
        let mut face = widget::row::with_capacity(2).align_y(Alignment::Center);
        face = face.push(look::avatar(
            account.me.as_deref().and_then(|id| model.avatar(id)),
            &name,
            32.0,
        ));
        if unread {
            face = face.push(look::symbol("emblem-unreadable-symbolic", 12));
        }
        widget::button::custom(face)
            .class(cosmic::theme::Button::Transparent)
            .name(model.tr("Switch account"))
            .on_press(toggle(MENU))
            .into()
    };
    let popup = widget::popover(trigger).position(widget::popover::Position::Bottom);
    if !model.is_open(MENU) {
        return popup.into();
    }
    let mut entries = widget::column::with_capacity(app.accounts.len() + 1);
    for (index, account) in app.accounts.iter().enumerate() {
        let id = account.id.clone();
        let name = account.display_label(app.locale);
        let detail = if account.is_linked() {
            account.phone().filter(|phone| *phone != name)
        } else {
            Some(model.tr("Not linked"))
        };
        let picture = account
            .me
            .as_ref()
            .and_then(|id| account.avatars.get(id))
            .and_then(Option::as_deref);
        let count = account.unread_chat_count();
        let current = index == app.active;
        let mut row = widget::row::with_children(vec![
            look::avatar(picture, &name, 32.0),
            widget::column::with_capacity(2)
                .push(widget::text::body(name))
                .push_maybe(detail.map(look::hint))
                .width(Length::Fill)
                .into(),
        ])
        .align_y(Alignment::Center)
        .spacing(cosmic::theme::spacing().space_xxs);
        if count > 0 {
            row = row.push(look::badge(count, !account.settings.notifications));
        }
        if current {
            row = row.push(look::symbol("object-select-symbolic", 16));
        }
        let notifications = account.settings.notifications;
        let select = widget::button::custom(row)
            .class(look::row_class())
            .width(Length::Fill)
            .on_press(edit("switch account", move |model| {
                model.open.remove(MENU);
                if !current {
                    model.app.actions.push(Action::SwitchAccount(id.clone()));
                }
            }));
        entries = entries.push(
            widget::row::with_children(vec![
                select.into(),
                look::icon_button(
                    if notifications {
                        "notifications-symbolic"
                    } else {
                        "notifications-disabled-symbolic"
                    },
                    model.tr(if notifications {
                        "Mute notifications"
                    } else {
                        "Unmute notifications"
                    }),
                    crate::model::Message::Do(Action::SetAccountNotifications(
                        account.id.clone(),
                        !notifications,
                    )),
                ),
            ])
            .align_y(Alignment::Center),
        );
    }
    let entries = entries.push(widget::divider::horizontal::light()).push(
        widget::button::standard(model.tr("Add account")).on_press(edit("add account", |model| {
            model.open.remove(MENU);
            model.app.actions.push(Action::AddAccount);
        })),
    );
    popup
        .popup(
            widget::container(widget::scrollable(entries))
                .padding(cosmic::theme::spacing().space_xxs)
                .width(300)
                .max_height(420)
                .class(cosmic::theme::Container::Dropdown),
        )
        .on_close(toggle(MENU))
        .into()
}
