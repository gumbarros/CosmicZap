//! The chat album, sticker preview and staged attachments.

use std::path::Path;

use cosmic::iced::{
    Alignment, Length,
    keyboard::{Key, Modifiers, key::Named},
    mouse::ScrollDelta,
};
use cosmic::widget as w;
use cosmiczap_core::{
    app::Pending,
    image_preview::PreviewState,
    model::{Action, Content, Dialog, MediaState},
};

use crate::{
    look, menu,
    model::{Element, Message, Model, Task, edit},
};

pub(super) fn photo(path: &Path) -> w::image::Image<'_, w::image::Handle> {
    w::image(w::image::Handle::from_path(path))
}

fn button<'a>(
    model: &Model,
    icon: &'static str,
    label: &'static str,
    action: Action,
) -> Element<'a> {
    look::icon_button(icon, model.tr(label), Message::Do(action))
}

fn after_close(action: Action) -> Message {
    Message::Batch(vec![Action::CloseImagePreview.into(), action.into()])
}

pub fn view(model: &Model) -> Option<Element<'_>> {
    let app = &model.app;
    if let Some(sticker) = &app.sticker_view {
        let mut column = w::column::with_capacity(6)
            .align_x(cosmic::iced::Alignment::Center)
            .push(button(
                model,
                "window-close-symbolic",
                "Close preview (Esc)",
                Action::CloseStickerPreview,
            ))
            .push(
                w::button::custom(
                    w::image(
                        super::picker::animated(model, sticker.path())
                            .unwrap_or_else(|| w::image::Handle::from_path(sticker.path())),
                    )
                    .height(Length::Fixed(220.0)),
                )
                .class(cosmic::theme::Button::Transparent)
                .on_press(Action::CloseStickerPreview.into()),
            );
        if let Some(name) = sticker.pack_name() {
            column = column.push(w::text::heading(name));
        }
        if let Some(publisher) = sticker.publisher() {
            column = column.push(look::hint(publisher));
        }
        if sticker.path().extension().is_none_or(|ext| ext != "was") {
            let (label, action) = sticker.favorite(&app.stickers_saved).map_or_else(
                || {
                    (
                        "Add to favorites",
                        Action::SaveSticker(sticker.path().to_owned()),
                    )
                },
                |saved| {
                    (
                        "Remove from favorites",
                        Action::ForgetSticker(saved.clone()),
                    )
                },
            );
            column = column.push(w::button::standard(model.tr(label)).on_press(action.into()));
        }
        return Some(w::container(column).center(Length::Fill).into());
    }
    let preview = app.image_preview.as_ref()?;
    let position = preview.position(&app.viewer_media);
    let item = position.and_then(|index| app.viewer_media.get(index));
    let clip = preview.shows_video(&app.viewer_media);
    let chat = preview.chat();
    let message = preview.message();
    let mut actions = Vec::new();
    if let Some(path) = preview.clip_path().or(preview.path()) {
        actions.push(menu::item(
            model.tr("Open in another app"),
            "document-open-symbolic",
            Action::OpenFile(path.to_owned()),
        ));
        actions.push(menu::item(
            model.tr(if clip { "Copy video" } else { "Copy image" }),
            "edit-copy-symbolic",
            if clip {
                Action::CopyFile(path.to_owned())
            } else {
                Action::CopyImage(path.to_owned())
            },
        ));
    }
    if let Some(item) = item {
        actions.push(menu::item(
            model.tr("Reply"),
            "mail-reply-sender-symbolic",
            after_close(Action::Reply(message.to_owned())),
        ));
        actions.push(menu::item(
            model.tr("React"),
            "face-smile-symbolic",
            after_close(Action::OpenReactionPicker {
                chat: chat.to_owned(),
                message: message.to_owned(),
                beside_menu: false,
                from_list: false,
            }),
        ));
        if app
            .conversations
            .get(chat)
            .and_then(|c| c.message(message))
            .is_none_or(cosmiczap_core::app::can_forward)
        {
            actions.push(menu::item(
                model.tr("Forward"),
                "mail-forward-symbolic",
                after_close(Action::ShowDialog(Dialog::Forward {
                    chat: chat.to_owned(),
                    messages: vec![message.to_owned()],
                })),
            ));
        }
        if let Some(path) = &item.path {
            actions.push(menu::item(
                model.tr("Save as…"),
                "document-save-as-symbolic",
                after_close(Action::SaveAttachmentAs {
                    path: path.clone(),
                    name: cosmiczap_core::ui::image_preview::save_name(
                        path,
                        item.video,
                        Some(item.timestamp),
                        "attachment",
                    ),
                }),
            ));
        } else {
            actions.push(menu::item(
                model.tr("Download"),
                "folder-download-symbolic",
                after_close(download(preview)),
            ));
        }
        actions.push(menu::item(
            model.tr("Show in the chat"),
            "go-jump-symbolic",
            after_close(Action::ScrollTo(message.to_owned())),
        ));
    }
    let name = "viewer.actions";
    let header = w::row::with_capacity(3)
        .align_y(cosmic::iced::Alignment::Center)
        .push(button(
            model,
            "window-close-symbolic",
            "Close preview (Esc)",
            Action::CloseImagePreview,
        ))
        .push_maybe(motion(model, preview))
        .push(
            w::text::heading(
                app.chat(chat)
                    .map(|chat| app.chat_title(chat))
                    .unwrap_or_default(),
            )
            .width(Length::Fill),
        )
        .push(menu::button(
            model,
            name,
            look::icon_button(
                "view-more-symbolic",
                model.tr("More options"),
                (!actions.is_empty()).then(|| crate::model::toggle(name)),
            ),
            || actions,
        ));
    let stage: Element<'_> = if clip || preview.motion().is_some() {
        video(model, preview, item.and_then(|item| item.path.as_deref()))
    } else if let Some(path) = preview.path() {
        if preview.is_fit() {
            w::container(photo(path).width(Length::Fill).height(Length::Fill))
                .center(Length::Fill)
                .into()
        } else {
            let size = model.size.height.min(model.size.width) * preview.scale();
            w::scrollable(photo(path).width(size).height(size))
                .direction(cosmic::iced::widget::scrollable::Direction::Both {
                    vertical: Default::default(),
                    horizontal: Default::default(),
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    } else {
        w::container(w::button::standard(model.tr("Download")).on_press(download(preview).into()))
            .center(Length::Fill)
            .into()
    };
    let stage: Element<'_> = if clip || !preview.is_fit() {
        stage
    } else {
        w::mouse_area(stage)
            .on_scroll(|delta| {
                let lines = match delta {
                    ScrollDelta::Lines { y, .. } => y,
                    ScrollDelta::Pixels { y, .. } => y / 60.0,
                };
                Action::ZoomImageBy(1.1_f32.powf(lines)).into()
            })
            .into()
    };
    let mut controls = w::row::with_capacity(5).align_y(cosmic::iced::Alignment::Center);
    if position.is_some_and(|at| at > 0) {
        controls = controls.push(button(
            model,
            "go-previous-symbolic",
            "Previous",
            Action::ViewerStep(-1),
        ));
    }
    if !clip {
        controls = controls
            .push(button(
                model,
                "zoom-out-symbolic",
                "Zoom out",
                Action::ZoomImageOut,
            ))
            .push(if preview.is_fit() {
                w::button::standard(model.tr("Fit"))
                    .name(model.tr("Show at original size"))
                    .on_press(Action::ImageActualSize.into())
            } else {
                w::button::standard(format!("{:.0}%", preview.scale() * 100.0))
                    .name(model.tr("Fit to the window (0)"))
                    .on_press(Action::FitImage.into())
            })
            .push(button(
                model,
                "zoom-in-symbolic",
                "Zoom in",
                Action::ZoomImageIn,
            ));
    }
    if position.is_some_and(|at| at + 1 < app.viewer_media.len()) {
        controls = controls.push(button(
            model,
            "go-next-symbolic",
            "Next",
            Action::ViewerStep(1),
        ));
    }
    let mut layout = w::column::with_capacity(4)
        .align_x(cosmic::iced::Alignment::Center)
        .spacing(cosmic::theme::spacing().space_xxs)
        .push(header)
        .push(stage)
        .push(controls);
    if app.viewer_media.len() > 1 {
        let start = position.unwrap_or(0).saturating_sub(12);
        let tiles = app
            .viewer_media
            .iter()
            .skip(start)
            .take(25)
            .map(|item| {
                let tile: Element<'_> = match item
                    .thumbnail
                    .as_deref()
                    .filter(|_| item.path.is_none() || item.video)
                {
                    Some(bytes) => w::image(look::picture(bytes)).width(48).height(48).into(),
                    None => match item.path.as_deref().filter(|_| !item.video) {
                        Some(path) => photo(path).width(48).height(48).into(),
                        None => look::symbol(
                            if item.video {
                                "video-x-generic-symbolic"
                            } else {
                                "image-x-generic-symbolic"
                            },
                            48,
                        ),
                    },
                };
                w::button::custom(tile)
                    .padding(4)
                    .class(cosmic::theme::Button::Transparent)
                    .name(cosmiczap_core::util::chat_stamp(app.locale, item.timestamp))
                    .on_press(
                        Action::ViewImage {
                            message: item.id.clone(),
                            card: item.card,
                        }
                        .into(),
                    )
                    .into()
            })
            .collect::<Vec<_>>();
        layout = layout.push(
            w::container(w::scrollable(w::row::with_children(tiles)).direction(
                cosmic::iced::widget::scrollable::Direction::Horizontal(Default::default()),
            ))
            .center_x(Length::Fill),
        );
    }
    Some(layout.height(Length::Fill).width(Length::Fill).into())
}

/// Plays the clip a motion photo carries, or goes back to the photo while it
/// plays. A clip that is not here yet is downloaded first.
fn motion<'a>(model: &Model, preview: &PreviewState) -> Option<Element<'a>> {
    let (chat, message) = (preview.chat(), preview.message());
    let Content::Image {
        motion: Some(motion),
        ..
    } = &model.app.conversations.get(chat)?.message(message)?.content
    else {
        return None;
    };
    if matches!(motion.state, MediaState::Downloading) {
        return Some(w::indeterminate_circular().size(18.0).into());
    }
    let message = message.to_owned();
    let (icon, label, action) = match (preview.motion().is_some(), &motion.path) {
        (true, _) => (
            "image-x-generic-symbolic",
            "Show the photo",
            Action::ViewImage {
                message,
                card: None,
            },
        ),
        (false, Some(path)) => (
            "media-playback-start-symbolic",
            "Play motion photo",
            Action::ExpandVideo {
                message,
                path: path.clone(),
            },
        ),
        (false, None) => (
            "media-playback-start-symbolic",
            "Play motion photo",
            Action::DownloadMotion {
                chat: chat.to_owned(),
                message,
            },
        ),
    };
    let label = match &motion.state {
        MediaState::Failed(error) if preview.motion().is_none() => error.clone(),
        _ => model.tr(label),
    };
    Some(look::icon_button(icon, label, Message::Do(action)))
}

fn download(preview: &PreviewState) -> Action {
    Action::Download {
        manual: true,
        chat: preview.chat().to_owned(),
        message: preview.message().to_owned(),
        card: preview.card(),
    }
}

fn video<'a>(model: &'a Model, preview: &'a PreviewState, path: Option<&Path>) -> Element<'a> {
    let message = preview.message();
    let app = &model.app;
    let status = app.video.status(message);
    let playing = status
        .as_ref()
        .is_some_and(|status| status.state == cosmiczap_core::video::State::Playing);
    let path = preview.clip_path().or(path);
    let play = path.map_or_else(
        || download(preview),
        |path| Action::PlayVideo {
            message: message.to_owned(),
            path: path.to_owned(),
        },
    );
    let mut column = w::column::with_capacity(3).align_x(cosmic::iced::Alignment::Center);
    let poster = preview
        .position(&app.viewer_media)
        .and_then(|index| app.viewer_media[index].thumbnail.as_deref());
    let picture: Element<'_> = if let Some(frame) = model.frames.get("viewer.video") {
        w::image(frame.handle.clone())
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
    } else {
        match poster {
            Some(bytes) => w::image(look::picture(bytes))
                .height(Length::Fill)
                .width(Length::Fill)
                .into(),
            None => w::container(look::symbol("video-x-generic-symbolic", 64))
                .center(Length::Fill)
                .into(),
        }
    };
    column = column.push(picture);
    if let Some(status) = status {
        let id = message.to_owned();
        column = column
            .push(
                w::slider(0.0..=1.0, status.fraction(), move |fraction| {
                    Action::SeekVideo {
                        message: id.clone(),
                        fraction,
                    }
                    .into()
                })
                .step(0.001_f32),
            )
            .push(look::hint(format!(
                "{} / {}",
                cosmiczap_core::util::duration(status.position.as_secs() as u32),
                cosmiczap_core::util::duration(status.total.as_secs() as u32)
            )));
    }
    column
        .push(
            w::row::with_capacity(3)
                .push(button(
                    model,
                    if playing {
                        "media-playback-pause-symbolic"
                    } else {
                        "media-playback-start-symbolic"
                    },
                    if playing { "Pause" } else { "Play" },
                    play,
                ))
                .push(button(
                    model,
                    if app.video.muted() {
                        "audio-volume-muted-symbolic"
                    } else {
                        "audio-volume-high-symbolic"
                    },
                    if app.video.muted() { "Unmute" } else { "Mute" },
                    Action::ToggleVideoSound,
                ))
                .push(
                    w::button::standard(format!("{}×", app.video.speed()))
                        .on_press(Action::CycleVideoSpeed.into()),
                ),
        )
        .height(Length::Fill)
        .into()
}

fn horizontal(content: Element<'_>) -> Element<'_> {
    w::scrollable(content)
        .direction(cosmic::iced::widget::scrollable::Direction::Horizontal(
            Default::default(),
        ))
        .width(Length::Fill)
        .into()
}

/// Reviews the selected attachment and sends through the regular composer action.
pub fn pending(model: &Model) -> Option<Element<'_>> {
    let app = &model.app;
    app.current_chat()?;
    let selected = model.value("pending.selection").parse::<u64>().ok();
    let selected = app
        .pending
        .iter()
        .find(|item| Some(item.id) == selected)
        .or_else(|| app.pending.first())?;
    let can_edit = match &selected.item {
        Pending::Picture { .. } => true,
        Pending::File(path) => Pending::is_picture_file(path),
        Pending::Document(_) => false,
    };
    let mut header = w::row::with_capacity(2).push(button(
        model,
        "window-close-symbolic",
        "Discard attachments",
        Action::ClearPending,
    ));
    if can_edit {
        header = header.push(button(
            model,
            "document-edit-symbolic",
            "Edit picture",
            Action::EditPicture(selected.id),
        ));
    }
    let tiles = app
        .pending
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let id = item.id;
            w::column::with_capacity(2)
                .push(
                    w::button::custom(attachment(model, item, 50.0))
                        .padding(4)
                        .class(look::row_class())
                        .name(file_name(&item.item))
                        .on_press(edit("select attachment", move |model| {
                            model.values.insert("pending.selection", id.to_string());
                        })),
                )
                .push(button(
                    model,
                    "edit-delete-symbolic",
                    "Remove attachment",
                    Action::RemovePending(index),
                ))
                .into()
        })
        .collect::<Vec<_>>();
    let tiles = w::row::with_children(tiles)
        .spacing(6)
        .push(look::icon_button(
            "list-add-symbolic",
            model.tr("Add attachments"),
            Message::Do(Action::Attach { documents: false }),
        ))
        .align_y(Alignment::Center);
    // The composer below holds the caption, View once and Send.
    Some(
        w::column::with_capacity(3)
            .push(header)
            .push(w::container(attachment(model, selected, 220.0)).center_x(Length::Fill))
            .push(horizontal(tiles.into()))
            .spacing(8)
            .into(),
    )
}

fn file_name(item: &Pending) -> String {
    match item {
        Pending::Picture { .. } => String::new(),
        Pending::File(path) | Pending::Document(path) => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

fn attachment<'a>(
    model: &Model,
    item: &'a cosmiczap_core::app::Staged,
    height: f32,
) -> Element<'a> {
    match &item.item {
        Pending::Picture { .. } => model
            .frames
            .get(&format!("pending.{}", item.id))
            .map_or_else(
                || w::indeterminate_circular().into(),
                |frame| w::image(frame.handle.clone()).height(height).into(),
            ),
        Pending::File(path) if Pending::is_picture_file(path) => photo(path).height(height).into(),
        _ => w::column::with_capacity(2)
            .push(look::symbol("text-x-generic-symbolic", 32))
            .push(w::text::caption(file_name(&item.item)))
            .max_width(150)
            .into(),
    }
}

pub fn key(model: &mut Model, key: &Key, modifiers: Modifiers) -> Option<Task> {
    if *key == Key::Named(Named::Escape) {
        return None;
    }
    if let Some(preview) = &model.app.image_preview {
        let action = match key.as_ref() {
            Key::Character("c") if modifiers.command() => {
                preview.clip_path().or(preview.path()).map(|path| {
                    if preview.shows_video(&model.app.viewer_media) {
                        Action::CopyFile(path.to_owned())
                    } else {
                        Action::CopyImage(path.to_owned())
                    }
                })
            }
            Key::Character("+" | "=") => Some(Action::ZoomImageIn),
            Key::Character("-") => Some(Action::ZoomImageOut),
            Key::Character("0") => Some(Action::FitImage),
            Key::Named(Named::ArrowLeft) if modifiers.is_empty() => Some(Action::ViewerStep(-1)),
            Key::Named(Named::ArrowRight) if modifiers.is_empty() => Some(Action::ViewerStep(1)),
            Key::Character(" ") if preview.shows_video(&model.app.viewer_media) => {
                preview.clip_path().map(|path| Action::PlayVideo {
                    message: preview.message().to_owned(),
                    path: path.to_owned(),
                })
            }
            _ => None,
        };
        model.app.actions.extend(action);
    }
    Some(Task::none())
}

pub fn settle(model: &mut Model) -> Task {
    model.frames.retain(|name, _| {
        !name.starts_with("pending.")
            || model
                .app
                .pending
                .iter()
                .any(|item| *name == format!("pending.{}", item.id))
    });
    let frames = model
        .app
        .pending
        .iter()
        .filter_map(|item| {
            let name = format!("pending.{}", item.id);
            if model.frames.contains_key(&name) {
                return None;
            }
            let Pending::Picture {
                width,
                height,
                rgba,
                ..
            } = &item.item
            else {
                return None;
            };
            let handle = if let Some(image) = &item.preview {
                w::image::Handle::from_rgba(image.width(), image.height(), image.as_raw().clone())
            } else {
                if *width.max(height) > cosmiczap_core::backend::picture_edit::PREVIEW_SIDE
                    || rgba.len() != width.checked_mul(*height)?.checked_mul(4)?
                {
                    return None;
                }
                w::image::Handle::from_rgba(*width as u32, *height as u32, rgba.as_ref().clone())
            };
            Some((
                name,
                crate::model::Frame {
                    source: Default::default(),
                    handle,
                },
            ))
        })
        .collect::<Vec<_>>();
    model.frames.extend(frames);
    let frame = model.app.image_preview.as_ref().and_then(|preview| {
        model.app.video.saw(preview.message());
        if model.app.video.message() != Some(preview.message()) {
            return None;
        }
        model.app.video.session.as_ref()?.last_frame.clone()
    });
    if let Some(frame) = frame {
        model.keep_frame("viewer.video", &frame);
    } else {
        model.frames.remove("viewer.video");
    }
    if let Some(sticker) = &model.app.sticker_view
        && sticker.animated()
    {
        let path = sticker.path().to_owned();
        return super::picker::animate(model, &path);
    }
    Task::none()
}
