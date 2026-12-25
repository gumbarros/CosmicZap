//! The camera viewfinder stages a photo for the chat that opened it.

use cosmic::iced::{
    Alignment, Length,
    keyboard::{Key, key::Named},
};
use cosmic::{theme, widget};
use cosmiczap_core::model::Action;

use crate::{
    look,
    model::{Element, Message, Model, Task},
};

const FRAME: &str = "camera-viewfinder";

pub fn view(model: &Model) -> Option<Element<'_>> {
    let camera = model.app.camera.as_ref()?;
    let frame = model.frames.get(FRAME);
    let failed = camera.error().is_some();
    let picture: Element<'_> = match frame.filter(|_| !failed) {
        Some(frame) => widget::image(frame.handle.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        None => widget::text::body(model.tr(if failed {
            "The camera could not open"
        } else {
            "Opening the camera…"
        }))
        .into(),
    };
    let spacing = theme::spacing();
    Some(
        widget::column::with_children(vec![
            widget::container(look::icon_button(
                "window-close-symbolic",
                model.tr("Close (Esc)"),
                Message::Do(Action::CloseCamera),
            ))
            .width(Length::Fill)
            .align_x(Alignment::End)
            .into(),
            widget::container(picture).center(Length::Fill).into(),
            look::icon_button(
                "camera-photo-symbolic",
                model.tr("Take photo (Enter)"),
                (frame.is_some() && !failed).then_some(Message::Do(Action::TakePhoto)),
            ),
        ])
        .align_x(Alignment::Center)
        .spacing(spacing.space_s)
        .padding(spacing.space_m)
        .into(),
    )
}

pub fn key(model: &mut Model, key: &Key) -> Option<Task> {
    let action = match key.as_ref() {
        Key::Named(Named::Escape) => Action::CloseCamera,
        Key::Named(Named::Enter) => {
            if model.frames.contains_key(FRAME)
                && model
                    .app
                    .camera
                    .as_ref()
                    .is_some_and(|camera| camera.error().is_none())
            {
                model.app.actions.push(Action::TakePhoto);
            }
            return Some(Task::none());
        }
        _ => return None,
    };
    model.app.actions.push(action);
    Some(Task::none())
}

/// Retain the latest preview only while its viewfinder is open.
pub fn settle(model: &mut Model) -> Task {
    let frame = model
        .app
        .camera
        .as_ref()
        .and_then(|camera| camera.preview());
    if let Some(frame) = frame {
        model.keep_video(FRAME, &frame);
    } else {
        model.frames.remove(FRAME);
    }
    Task::none()
}
