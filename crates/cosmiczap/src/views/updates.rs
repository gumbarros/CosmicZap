//! The status list, its viewer, and the account's status draft.

use std::path::Path;
use std::time::Duration;

use cosmic::iced::{
    Alignment, Length,
    keyboard::{Key, key::Named},
};
use cosmic::{theme, widget};
use cosmiczap_core::model::{Action, Content, Page, STATUS_LIFE_SECS, StatusUpdate};
use cosmiczap_core::ui::updates::{BACKGROUNDS, Group, grouped};
use cosmiczap_core::{util, video};

use crate::{
    look,
    model::{Element, Message, Model, Task, edit},
};

const FRAME: &str = "status-video";
const DRAFT: &str = "status-text";
const FILE_READY: &str = "status-file-ready";
const SEEK: &str = "status-seek";

fn groups(model: &Model) -> Vec<Group> {
    let mut groups = grouped(&model.app.statuses);
    for group in &mut groups {
        if !group.ours()
            && let Some(name) = model
                .app
                .contacts
                .get(&group.sender)
                .and_then(|contact| contact.full_name.as_ref())
                .filter(|name| !name.trim().is_empty())
        {
            group.name.clone_from(name);
        }
    }
    groups
}

pub fn list(model: &Model) -> Element<'_> {
    let spacing = theme::spacing();
    let header = widget::row::with_children(vec![
        widget::text::title3(model.tr("Updates"))
            .width(Length::Fill)
            .into(),
        look::icon_button(
            "document-edit-symbolic",
            model.tr("New status"),
            Message::Do(Action::ComposeStatus),
        ),
    ])
    .align_y(Alignment::Center);
    let groups = groups(model);
    let body = if groups.is_empty() {
        let (title, body) = if model.app.statuses_loaded {
            (
                "No updates",
                "Status updates from your contacts, and the ones you post, appear here for 24 hours.",
            )
        } else {
            ("Loading…", "Reading this account's status updates.")
        };
        look::empty("view-refresh-symbolic", model.tr(title), model.tr(body))
    } else {
        widget::scrollable(widget::column::with_children(
            groups
                .into_iter()
                .map(|group| status_row(model, group))
                .collect::<Vec<_>>(),
        ))
        .height(Length::Fill)
        .into()
    };
    widget::column::with_children(vec![header.into(), body])
        .height(Length::Fill)
        .padding(spacing.space_xs)
        .spacing(spacing.space_xxs)
        .into()
}

fn status_row(model: &Model, group: Group) -> Element<'static> {
    let title = group.title(model.app.locale);
    let count = group.statuses.len();
    let unseen = group.unseen();
    let summary = if count == 1 {
        model.tr("1 update")
    } else {
        model
            .tr("{count} updates")
            .replace("{count}", &count.to_string())
    };
    let summary = if unseen == 0 {
        summary
    } else {
        format!(
            "{summary} · {}",
            model
                .tr("{count} new")
                .replace("{count}", &unseen.to_string())
        )
    };
    let selected = model.app.status_viewer.as_deref() == Some(group.sender.as_str())
        && !model.app.status_composing;
    let stamp = util::chat_stamp(model.app.locale, group.latest());
    let spoken = format!("{title}, {summary}, {stamp}");
    let avatar = widget::container(look::avatar(model.avatar(&group.sender), &group.name, 40.0))
        .padding(theme::spacing().space_xxxs)
        .class(theme::Container::custom(move |theme| {
            let colors = theme.cosmic();
            cosmic::iced::widget::container::Style {
                border: cosmic::iced::Border {
                    radius: 24.0.into(),
                    width: 2.0,
                    color: if unseen > 0 {
                        colors.accent_color().into()
                    } else {
                        theme.current_container().divider.into()
                    },
                },
                ..Default::default()
            }
        }));
    let content = widget::row::with_children(vec![
        avatar.into(),
        widget::column::with_children(vec![
            widget::text::body(title).into(),
            look::hint(summary).into(),
            if unseen > 0 {
                look::accent_text(stamp).into()
            } else {
                look::hint(stamp).into()
            },
        ])
        .width(Length::Fill)
        .into(),
    ])
    .spacing(theme::spacing().space_xxs)
    .align_y(Alignment::Center);
    widget::button::custom(content)
        .width(Length::Fill)
        .name(spoken)
        .selected(selected)
        .class(look::row_class())
        .on_press(Message::Do(Action::OpenStatusSender(group.sender)))
        .into()
}

pub fn view(model: &Model) -> Element<'_> {
    if model.app.status_composing {
        return composer(model);
    }
    if let Some(group) = shown_group(model) {
        return viewer(model, &group);
    }
    look::empty(
        "view-refresh-symbolic",
        model.tr("Updates"),
        model.tr("Click a person to see their status. Updates disappear after 24 hours."),
    )
}

fn shown_group(model: &Model) -> Option<Group> {
    let sender = model.app.status_viewer.as_deref()?;
    groups(model)
        .into_iter()
        .find(|group| group.sender == sender)
}

fn viewer<'a>(model: &'a Model, group: &Group) -> Element<'a> {
    let index = model
        .app
        .status_index
        .min(group.statuses.len().saturating_sub(1));
    let Some(status) = group.statuses.get(index) else {
        return widget::space().into();
    };
    if !status.viewed
        && model.focused
        && model.app.window_focused
        && model.app.dialog.is_none()
        && !model.app.show_update
    {
        model.ask(Action::MarkStatusViewed {
            id: status.id.clone(),
            sender: status.sender.clone(),
        });
    }
    let heading = widget::column::with_children(vec![
        widget::text::title3(group.title(model.app.locale)).into(),
        look::hint(util::chat_stamp(model.app.locale, status.timestamp)).into(),
    ])
    .width(Length::Fill);
    let header = widget::row::with_children(vec![
        look::avatar(model.avatar(&group.sender), &group.name, 40.0),
        heading.into(),
        look::icon_button(
            "window-close-symbolic",
            model.tr("Close"),
            Message::Do(Action::CloseStatusViewer),
        ),
    ])
    .align_y(Alignment::Center)
    .spacing(theme::spacing().space_xxs);
    let bars = widget::row::with_children(
        (0..group.statuses.len())
            .map(|at| {
                widget::determinate_linear(if at <= index { 1.0 } else { 0.0 })
                    .width(Length::Fill)
                    .into()
            })
            .collect::<Vec<_>>(),
    )
    .spacing(theme::spacing().space_xxxs);
    let navigation = widget::row::with_capacity(3)
        .push_maybe((index > 0).then(|| {
            look::icon_button(
                "go-previous-symbolic",
                model.tr("Previous"),
                Message::Do(Action::PreviousStatus),
            )
        }))
        .push(widget::space::horizontal().width(Length::Fill))
        .push_maybe((index + 1 < group.statuses.len()).then(|| {
            look::icon_button(
                "go-next-symbolic",
                model.tr("Next"),
                Message::Do(Action::NextStatus),
            )
        }));
    pane(vec![
        header.into(),
        bars.into(),
        post(model, status),
        navigation.into(),
    ])
}

fn pane(children: Vec<Element<'_>>) -> Element<'_> {
    let spacing = theme::spacing();
    widget::column::with_children(children)
        .spacing(spacing.space_s)
        .padding(spacing.space_s)
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
}

fn media_height(model: &Model) -> f32 {
    (model.size.height * 0.52).clamp(120.0, 480.0)
}

fn post<'a>(model: &'a Model, status: &StatusUpdate) -> Element<'a> {
    let content = match &status.content {
        Content::Text { text, .. } => status_color(
            widget::container(
                widget::text::title2(text.clone())
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
            )
            .center_y(Length::Fixed(media_height(model)))
            .into(),
            status.background.unwrap_or(BACKGROUNDS[0]),
        ),
        Content::Image { caption, media, .. } | Content::Video { caption, media, .. } => {
            let video = matches!(status.content, Content::Video { .. });
            let path = media
                .path
                .as_deref()
                .filter(|_| model.values.contains_key(FILE_READY));
            let picture = match path {
                Some(path) if video => clip(model, &status.id, path),
                Some(path) => file_image(model, path),
                None => missing(
                    model,
                    &status.id,
                    video,
                    media.path.is_some() || status.download_failed,
                ),
            };
            widget::column::with_capacity(2)
                .push(picture)
                .push_maybe(
                    caption
                        .clone()
                        .map(|caption| widget::text::body(caption).align_x(Alignment::Center)),
                )
                .align_x(Alignment::Center)
                .spacing(theme::spacing().space_xs)
                .into()
        }
        other => look::hint(other.summary_in(model.app.locale)).into(),
    };
    widget::scrollable(
        widget::container(content)
            .width(Length::Fill)
            .padding(theme::spacing().space_xs)
            .class(theme::Container::Card),
    )
    .height(Length::Fill)
    .into()
}

fn file_image(model: &Model, path: &Path) -> Element<'static> {
    widget::image(widget::image::Handle::from_path(path))
        .height(media_height(model))
        .width(Length::Fill)
        .into()
}

/// This colour belongs to the status content and is sent with it.
fn status_color(content: Element<'_>, background: u32) -> Element<'_> {
    let [_, red, green, blue] = background.to_be_bytes();
    widget::container(content)
        .padding(theme::spacing().space_s)
        .width(Length::Fill)
        .class(theme::Container::custom(move |theme| {
            cosmic::iced::widget::container::Style {
                background: Some(cosmic::iced::Color::from_rgb8(red, green, blue).into()),
                text_color: Some(theme.cosmic().palette.neutral_10.into()),
                border: cosmic::iced::Border {
                    radius: theme.cosmic().corner_radii.radius_s.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
}

fn missing(model: &Model, id: &str, video: bool, failed: bool) -> Element<'static> {
    let label = match (video, failed) {
        (true, true) => "Could not download the video",
        (true, false) => "Downloading the video…",
        (false, true) => "Could not download the picture",
        (false, false) => "Downloading the picture…",
    };
    widget::column::with_capacity(2)
        .push(widget::text::body(model.tr(label)))
        .push_maybe(failed.then(|| {
            widget::button::standard(model.tr("Try again"))
                .on_press(Message::Do(Action::RetryStatusMedia { id: id.to_owned() }))
        }))
        .spacing(theme::spacing().space_xs)
        .into()
}

fn clip(model: &Model, id: &str, path: &Path) -> Element<'static> {
    let play = Message::Do(Action::PlayVideo {
        message: id.to_owned(),
        path: path.to_owned(),
    });
    let mut column = widget::column::with_capacity(3).spacing(theme::spacing().space_xxs);
    let status = model.app.video.status(id);
    if let Some(frame) = model.frames.get(FRAME) {
        column = column.push(
            widget::button::custom(
                widget::image(frame.handle.clone())
                    .height(media_height(model))
                    .width(Length::Fill),
            )
            .width(Length::Fill)
            .name(model.tr("Play or pause the video"))
            .on_press(play.clone()),
        );
    } else if status.is_some() {
        column = column.push(
            widget::container(widget::indeterminate_circular().size(28.0))
                .width(Length::Fill)
                .height(media_height(model))
                .center(Length::Fill),
        );
    } else {
        column = column.push(look::icon_button(
            "media-playback-start-symbolic",
            model.tr("Play or pause the video"),
            play.clone(),
        ));
    }
    if let Some(status) = status {
        let playing = status.state == video::State::Playing;
        let muted = model.app.video.muted();
        let time = format!(
            "{} / {}",
            util::duration(status.position.as_secs() as u32),
            util::duration(status.total.as_secs() as u32)
        );
        column = column.push(
            widget::row::with_children(vec![
                look::icon_button(
                    if playing {
                        "media-playback-pause-symbolic"
                    } else {
                        "media-playback-start-symbolic"
                    },
                    model.tr(if playing { "Pause" } else { "Play" }),
                    play,
                ),
                look::hint(time).width(Length::Fill).into(),
                widget::button::standard(cosmiczap_core::audio::speed_label(
                    model.app.video.speed(),
                ))
                .on_press(Message::Do(Action::CycleVideoSpeed))
                .into(),
                look::icon_button(
                    if muted {
                        "audio-volume-muted-symbolic"
                    } else {
                        "audio-volume-high-symbolic"
                    },
                    model.tr(if muted { "Unmute" } else { "Mute" }),
                    Message::Do(Action::ToggleVideoSound),
                ),
            ])
            .align_y(Alignment::Center),
        );
        let id = id.to_owned();
        let fraction = model
            .value(SEEK)
            .parse()
            .unwrap_or_else(|_| status.fraction());
        column = column.push(
            widget::slider(0.0..=1.0, fraction, |fraction| {
                edit("preview status seek", move |model| {
                    model.values.insert(SEEK, fraction.to_string());
                })
            })
            .step(0.001_f32)
            .on_release(edit("seek status video", move |model| {
                // Restart the decoder only after the reader releases the slider.
                if let Some(fraction) = model
                    .values
                    .remove(SEEK)
                    .and_then(|value| value.parse().ok())
                    && model.app.video.message() == Some(id.as_str())
                {
                    model.app.actions.push(Action::SeekVideo {
                        message: id.clone(),
                        fraction,
                    });
                }
            })),
        );
    }
    column.into()
}

fn composer(model: &Model) -> Element<'_> {
    let app = &model.app;
    let header = widget::row::with_children(vec![
        widget::text::title3(model.tr("New status"))
            .width(Length::Fill)
            .into(),
        look::icon_button(
            "window-close-symbolic",
            model.tr("Close"),
            Message::Do(Action::ComposeStatus),
        ),
    ])
    .align_y(Alignment::Center);
    let posting = app.status_posting.is_some();
    if let Some(path) = &app.status_image {
        let caption = app.status_caption.trim();
        return pane(vec![
            header.into(),
            widget::scrollable(file_image(model, path))
                .height(Length::Fill)
                .into(),
            widget::text_input(model.tr("Caption"), app.status_caption.as_str())
                .on_input(|text| {
                    edit("status caption", move |model| {
                        model.app.status_caption.clone_from(&text)
                    })
                })
                .into(),
            widget::row::with_capacity(2)
                .push(look::icon_button(
                    "user-trash-symbolic",
                    model.tr("Remove the picture"),
                    edit("remove status picture", |model| {
                        model.app.status_image = None
                    }),
                ))
                .push(look::icon_button(
                    "mail-send-symbolic",
                    model.tr("Post"),
                    (!posting).then(|| {
                        Message::Do(Action::PostStatusImage {
                            path: path.clone(),
                            caption: (!caption.is_empty()).then(|| caption.to_owned()),
                        })
                    }),
                ))
                .into(),
        ]);
    }
    let editor = model
        .editors
        .get(DRAFT)
        .map(|content| {
            widget::text_editor::text_editor(content)
                .placeholder(model.tr("Type a status"))
                .height(Length::Fill)
                .on_action(|action| {
                    edit("status text", move |model| {
                        if let Some(content) = model.editors.get_mut(DRAFT) {
                            content.perform(action.clone());
                            model.app.status_text = editor_text(content);
                        }
                    })
                })
                .into()
        })
        .unwrap_or_else(|| widget::space().height(Length::Fill).into());
    let swatches = BACKGROUNDS
        .into_iter()
        .zip(["Green", "Blue", "Purple", "Red", "Olive", "Gray"])
        .map(|(background, label)| {
            widget::button::custom(status_color(
                widget::text::caption(model.tr(label)).into(),
                background,
            ))
            .class(if app.status_background == background {
                theme::Button::Suggested
            } else {
                theme::Button::Standard
            })
            .name(model.tr(label))
            .on_press(edit("status background", move |model| {
                model.app.status_background = background
            }))
            .into()
        })
        .collect();
    pane(vec![
        header.into(),
        status_color(editor, app.status_background),
        widget::flex_row(swatches)
            .spacing(theme::spacing().space_xxxs)
            .into(),
        widget::row::with_children(vec![
            look::icon_button(
                "image-x-generic-symbolic",
                model.tr("Add a picture"),
                Message::Do(Action::PickStatusImage),
            ),
            look::icon_button(
                "mail-send-symbolic",
                model.tr("Post"),
                (!posting && !app.status_text.trim().is_empty()).then(|| {
                    Message::Do(Action::PostStatusText {
                        text: app.status_text.trim().to_owned(),
                        background: app.status_background,
                    })
                }),
            ),
        ])
        .into(),
    ])
}

fn editor_text(content: &widget::text_editor::Content) -> String {
    let mut text = content.text();
    if text.ends_with('\n') {
        text.pop();
    }
    text
}

pub fn key(model: &mut Model, key: &Key, captured: bool) -> Option<Task> {
    if captured || model.app.status_composing {
        return None;
    }
    let group = shown_group(model)?;
    let index = model
        .app
        .status_index
        .min(group.statuses.len().saturating_sub(1));
    let action = match key.as_ref() {
        Key::Named(Named::ArrowLeft) if index > 0 => Action::PreviousStatus,
        Key::Named(Named::ArrowRight) if index + 1 < group.statuses.len() => Action::NextStatus,
        _ => return None,
    };
    model.app.actions.push(action);
    Some(Task::none())
}

/// Advances visible-post work with the core's clock. Queue at most one
/// follow-up frame so an unfocused window cannot keep sending receipts.
pub(super) fn settle(model: &mut Model) {
    model.values.remove(FILE_READY);
    if model.app.page != Page::Updates || model.app.app_lock.is_locked() {
        model.frames.remove(FRAME);
        model.values.remove(SEEK);
        model.editors.remove(DRAFT);
        return;
    }
    let now = util::now();
    if let Some(expiry) = model
        .app
        .statuses
        .iter()
        .filter(|status| status.is_live(now))
        .map(|status| status.timestamp + STATUS_LIFE_SECS)
        .min()
    {
        let _ = model
            .wake
            .send(Duration::from_secs((expiry - now).max(1) as u64));
    }
    if model.app.status_composing {
        let app_text = model.app.status_text.as_str();
        if model
            .editors
            .get(DRAFT)
            .is_none_or(|content| editor_text(content) != app_text)
        {
            model
                .editors
                .insert(DRAFT, widget::text_editor::Content::with_text(app_text));
        }
    } else {
        model.editors.remove(DRAFT);
    }
    let covered = model.app.camera.is_some()
        || model.app.picture_edit.is_some()
        || model.app.image_preview.is_some()
        || model.app.sticker_view.is_some()
        || (model.app.call.is_some() && !model.app.call_surface_hidden)
        || model.app.dialog.is_some()
        || model.app.show_update;
    let mut frame = None;
    if !model.app.status_composing
        && !covered
        && model.app.is_linked()
        && model.app.status_viewer.is_some()
    {
        if let Some(group) = shown_group(model) {
            let index = model
                .app
                .status_index
                .min(group.statuses.len().saturating_sub(1));
            if let Some(status) = group.statuses.get(index) {
                frame = settle_post(model, status);
            }
        } else {
            model.app.actions.push(Action::CloseStatusViewer);
            let _ = model.wake.send(std::time::Duration::ZERO);
        }
    }
    if let Some(frame) = frame {
        model.keep_frame(FRAME, &frame);
    } else {
        model.frames.remove(FRAME);
        model.values.remove(SEEK);
    }
}

fn settle_post(
    model: &mut Model,
    status: &StatusUpdate,
) -> Option<std::sync::Arc<cosmiczap_core::ColorImage>> {
    let mut actions = Vec::new();
    let mut frame = None;
    if let Content::Image { media, .. } | Content::Video { media, .. } = &status.content {
        let path = media.path.as_deref().filter(|path| path.is_file());
        if path.is_some() {
            model.values.insert(FILE_READY, String::new());
        }
        if matches!(status.content, Content::Video { .. }) {
            if let Some(path) = path {
                if model.app.video_status.as_deref() != Some(status.id.as_str()) {
                    actions.push(Action::PlayVideo {
                        message: status.id.clone(),
                        path: path.to_owned(),
                    });
                }
                if model.app.video.message() == Some(status.id.as_str()) {
                    model.app.video.saw(&status.id);
                    frame = model
                        .app
                        .video
                        .session
                        .as_ref()
                        .and_then(|session| session.last_frame.clone());
                }
            } else if media.path.is_none()
                && !status.download_failed
                && !model.app.status_videos_asked.contains(&status.id)
            {
                actions.push(Action::FetchStatusVideo {
                    id: status.id.clone(),
                });
            }
        }
    }
    if !actions.is_empty() {
        model.app.actions.extend(actions);
        let _ = model.wake.send(std::time::Duration::ZERO);
    }
    frame
}
