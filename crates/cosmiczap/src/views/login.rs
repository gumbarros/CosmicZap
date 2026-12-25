//! Phone linking by QR or a code entered on the phone.

use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmiczap_core::backend::LinkStatus;
use cosmiczap_core::model::{Action, Dialog};

use crate::look;
use crate::model::{Element, Message, Model, Task};

pub fn view(model: &Model) -> Element<'_> {
    let app = &model.app;
    let mut body = widget::column::with_capacity(4)
        .spacing(cosmic::theme::spacing().space_s)
        .align_x(Alignment::Center);
    body = match &app.link {
        LinkStatus::Starting | LinkStatus::Connecting => {
            body.push(busy(model.tr("Connecting to WhatsApp…")))
        }
        LinkStatus::Connected | LinkStatus::Disconnected { .. } => {
            body.push(busy(model.tr("Linked. Waiting for your chats…")))
        }
        LinkStatus::LoggedOut => body
            .push(look::symbol("phone-symbolic", 28))
            .push(widget::text::body(model.tr(
                "This computer was unlinked from your phone. Requesting a new code.",
            )))
            .push(busy(model.tr("Requesting a new code…"))),
        LinkStatus::Failed(message) => {
            let mut failure = body
                .push(look::symbol("dialog-error-symbolic", 28))
                .push(widget::text::body(message.as_str()))
                .push(
                    widget::button::suggested(model.tr("Try again"))
                        .on_press(Message::Do(Action::Reconnect)),
                );
            if message.contains("OS keyring key is missing")
                || message.contains("archive key in the OS keyring is invalid")
                || message.contains("could not be unlocked with its OS keyring key")
            {
                failure = failure.push(
                    widget::button::standard(model.tr("Start over…"))
                        .on_press(Message::Do(Action::ShowDialog(Dialog::ConfirmStartOver))),
                );
            }
            failure
        }
        LinkStatus::Unlinked {
            qr,
            pair_code,
            pairing_phone,
        } => {
            if let Some(code) = pair_code {
                body.push(pairing(model, code, pairing_phone.as_deref()))
            } else if let Some(phone) = pairing_phone {
                body.push(busy(
                    model
                        .tr("Requesting a code for +{phone}…")
                        .replace("{phone}", phone),
                ))
            } else if qr.is_some() {
                body.push(qr_view(model))
            } else {
                body.push(busy(model.tr("Waiting for a code from WhatsApp…")))
            }
        }
    };
    if app.has_several_accounts() {
        body = body.push(if app.adding_account {
            widget::button::standard(model.tr("Cancel"))
                .on_press(Message::Do(Action::CancelAddAccount))
                .into()
        } else {
            super::accounts::switcher(model, Some(model.tr("Use another account")))
        });
        if !app.adding_account {
            body = body.push(
                widget::button::destructive(model.tr("Remove this account")).on_press(Message::Do(
                    Action::ShowDialog(Dialog::ConfirmRemoveAccount(app.account().id.clone())),
                )),
            );
        }
    }
    card(
        model,
        "A native WhatsApp client.",
        body.push(look::hint(model.tr(
            "Unofficial client. Using it may be against WhatsApp's terms of service.",
        )))
        .into(),
    )
}

/// Linking and unlocking share the same centered card and scroll on short windows.
pub(super) fn card<'a>(model: &'a Model, tagline: &'static str, body: Element<'a>) -> Element<'a> {
    let spacing = cosmic::theme::spacing();
    let content = widget::column::with_children(vec![
        look::symbol("chat-symbolic", 64),
        widget::text::title1(model.tr("CosmicZap")).into(),
        look::hint(model.tr(tagline)).into(),
        body,
    ])
    .spacing(spacing.space_s)
    .align_x(Alignment::Center);
    let card = widget::container(content)
        .class(cosmic::theme::Container::Card)
        .padding(spacing.space_m)
        .max_width(460);
    widget::container(widget::scrollable(
        widget::container(card).center_x(Length::Fill),
    ))
    .center(Length::Fill)
    .padding(spacing.space_xs)
    .into()
}

pub(super) fn busy(label: String) -> Element<'static> {
    widget::row::with_children(vec![
        widget::progress_bar::indeterminate_circular()
            .size(18.0)
            .into(),
        widget::text::body(label).into(),
    ])
    .spacing(cosmic::theme::spacing().space_xxs)
    .align_y(Alignment::Center)
    .into()
}

fn steps(model: &Model, last: &'static str) -> Element<'static> {
    widget::column::with_children(
        [
            "Open WhatsApp on your phone",
            "Tap Menu or Settings, then Linked devices",
            last,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, step)| {
            widget::text::body(format!("{}. {}", index + 1, model.tr(step))).into()
        })
        .collect::<Vec<_>>(),
    )
    .spacing(cosmic::theme::spacing().space_xxs)
    .into()
}

fn qr_view(model: &Model) -> Element<'_> {
    let code: Element<'_> = if let Some((_, data)) = &model.qr {
        widget::qr_code::QRCode::new(data).cell_size(3).into()
    } else {
        look::symbol("dialog-error-symbolic", 32)
    };
    widget::column::with_children(vec![
        widget::text::heading(model.tr("Link this computer")).into(),
        code,
        steps(model, "Tap Link a device and point the phone at this code"),
        widget::button::standard(model.tr("Link with phone number instead"))
            .on_press(Message::Do(Action::ShowDialog(Dialog::PairWithPhone)))
            .into(),
    ])
    .align_x(Alignment::Center)
    .spacing(cosmic::theme::spacing().space_s)
    .into()
}

fn pairing(model: &Model, code: &str, phone: Option<&str>) -> Element<'static> {
    let shown = match (code.get(..4), code.get(4..)) {
        (Some(first), Some(last)) if code.len() == 8 && !code.contains('-') => {
            format!("{first}-{last}")
        }
        _ => code.to_owned(),
    };
    widget::column::with_capacity(5)
        .push(widget::text::heading(
            model.tr("Enter this code on your phone"),
        ))
        .push_maybe(
            phone.map(|phone| look::hint(model.tr("for +{phone}").replace("{phone}", phone))),
        )
        .push(widget::text::title1(shown))
        .push(steps(
            model,
            "Tap Link a device, then Link with phone number instead",
        ))
        .push(
            widget::button::standard(model.tr("Copy code"))
                .on_press(Message::Do(Action::CopyText(code.to_owned()))),
        )
        .align_x(Alignment::Center)
        .spacing(cosmic::theme::spacing().space_s)
        .into()
}

pub fn settle(model: &mut Model) -> Task {
    if let LinkStatus::Unlinked { qr: Some(qr), .. } = &model.app.link {
        if !model
            .qr
            .as_ref()
            .is_some_and(|(previous, _)| previous == qr)
        {
            model.qr = widget::qr_code::Data::new(qr)
                .ok()
                .map(|data| (qr.clone(), data));
        }
    } else {
        model.qr = None;
    }
    super::lock::settle(model)
}
