//! The locked window exposes only unlocking and unlink recovery.

use cosmic::iced::widget::Id;
use cosmic::widget;
use cosmiczap_core::app_lock::Forgetting;
use cosmiczap_core::model::Action;

use crate::model::{Element, Message, Model, Task, edit};

const PASSWORD: &str = "app-lock-password";

pub fn view(model: &Model) -> Element<'_> {
    let lock = &model.app.app_lock;
    let body = match lock.forgetting {
        Forgetting::No | Forgetting::Refused => password(model),
        Forgetting::Confirming => widget::column::with_children(vec![
            widget::text::heading(model.tr("Unlink this computer?")).into(),
            widget::text::body(model.tr("Without the password, the only way back in is to unlink. This removes the device from WhatsApp, deletes the chats stored here, and turns the app lock off. You can link again with a new code.")).into(),
            widget::button::destructive(model.tr("Unlink")).on_press(Message::Do(Action::UnlinkLockedApp)).into(),
            widget::button::standard(model.tr("Cancel")).on_press(Message::Do(Action::ForgotAppPassword(false))).into(),
        ]).spacing(cosmic::theme::spacing().space_s).into(),
        Forgetting::Unlinking => super::login::busy(model.tr("Unlinking this computer…")),
    };
    super::login::card(model, "CosmicZap is locked", body)
}

fn password(model: &Model) -> Element<'_> {
    let lock = &model.app.app_lock;
    let submit = lock.can_try().then_some(Message::Do(Action::UnlockApp));
    let mut input = widget::secure_input(model.tr("Password"), lock.entry.as_str(), None, true)
        .id(Id::new(PASSWORD));
    if !lock.checking() {
        input = input.on_input(|value| {
            edit("lock password", move |model| {
                model.app.app_lock.entry.clone_from(&value);
            })
        });
    }
    if let Some(action) = &submit {
        input = input.on_submit({
            let action = action.clone();
            move |_| action.clone()
        });
    }
    let status = if let Some(wait) = lock.wait_left() {
        let seconds = wait.as_secs_f32().ceil().max(1.0) as u64;
        Some(
            model
                .tr("Too many wrong passwords. Try again in {seconds} s.")
                .replace("{seconds}", &seconds.to_string()),
        )
    } else {
        lock.wrong.then(|| model.tr("Wrong password. Try again."))
    };
    widget::column::with_capacity(5)
        .push(widget::text::body(
            model.tr("Enter your password to unlock."),
        ))
        .push(input)
        .push_maybe(
            (lock.forgetting == Forgetting::Refused)
                .then(|| widget::text::body(model.app.unlink_refused().into_owned())),
        )
        .push_maybe(status.map(widget::text::body))
        .push(if lock.checking() {
            super::login::busy(model.tr("Unlock"))
        } else {
            widget::button::suggested(model.tr("Unlock"))
                .on_press_maybe(submit)
                .into()
        })
        .push(
            widget::button::standard(model.tr("Forgot password? Unlink this computer"))
                .on_press(Message::Do(Action::ForgotAppPassword(true))),
        )
        .spacing(cosmic::theme::spacing().space_s)
        .into()
}

pub(super) fn settle(model: &mut Model) -> Task {
    let lock = &model.app.app_lock;
    if !lock.is_locked()
        || !matches!(lock.forgetting, Forgetting::No | Forgetting::Refused)
        || lock.checking()
    {
        model.values.remove(PASSWORD);
        return Task::none();
    }
    if let Some(wait) = lock.wait_left() {
        let _ = model
            .wake
            .send(wait.min(std::time::Duration::from_millis(250)));
    }
    if model.values.insert(PASSWORD, String::new()).is_none() {
        widget::text_input::focus(Id::new(PASSWORD))
    } else {
        Task::none()
    }
}
