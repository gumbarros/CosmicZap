//! Attachments keep their own download and playback controls.

use super::{
    Action, Content, Element, Event, Message, Model, Place, animation, button, column, legacy, row,
};
use crate::model::Task;
use crate::{look, menu};
use cosmic::iced::{ContentFit, Length, widget::mouse_area};
use cosmic::widget;
use cosmiczap_core::{
    audio,
    model::{Media, MediaState, Motion},
    util, video,
};
use std::path::Path;

pub(super) fn download(message: &Message, manual: bool, card: Option<usize>) -> Action {
    Action::Download {
        manual,
        card,
        chat: message.chat.clone(),
        message: message.id.clone(),
    }
}

pub(super) fn preview(message: &Message, path: &Path, card: Option<usize>) -> Action {
    Action::PreviewImage {
        path: path.to_owned(),
        chat: message.chat.clone(),
        message: message.id.clone(),
        card,
    }
}

pub(super) fn thumbnail(bytes: Option<&[u8]>) -> Option<widget::image::Handle> {
    bytes.map(look::picture)
}

/// A sensor asks only when the row reaches the scroll viewport.
fn auto<'a>(
    model: &Model,
    message: &Message,
    media: &Media,
    card: Option<usize>,
    content: Element<'a>,
) -> Element<'a> {
    if model.app.is_connected()
        && media.path.is_none()
        && media.state == MediaState::Idle
        && media.is_within_download_limit()
        && (model.app.settings.auto_download || matches!(message.content, Content::Sticker { .. }))
    {
        let action = download(message, false, card);
        cosmic::iced::widget::sensor(content)
            .key((
                model.app.account().id.clone(),
                message.chat.clone(),
                message.id.clone(),
                card,
            ))
            .on_show(move |_| {
                crate::model::edit("visible attachment", {
                    let action = action.clone();
                    move |model| model.ask(action.clone())
                })
            })
            .into()
    } else {
        content
    }
}

fn progress<'a>(model: &Model, message: &Message, card: Option<usize>) -> Element<'a> {
    let key = card.map(|card| format!("{}-card-{card}", message.id));
    let percent = model
        .app
        .download_progress
        .get(&message.chat)
        .and_then(|by_id| by_id.get(key.as_deref().unwrap_or(&message.id)))
        .copied();
    column()
        .push(look::hint(model.tr("Downloading…")))
        .push_maybe(percent.map(|percent| widget::determinate_linear(f32::from(percent) / 100.0)))
        .into()
}

fn transfer<'a>(
    model: &'a Model,
    message: &Message,
    media: &Media,
    card: Option<usize>,
    play: bool,
) -> Element<'a> {
    if media.state == MediaState::Downloading {
        return progress(model, message, card);
    }
    let action = download(message, true, card);
    let press = if play {
        Event::Batch(vec![
            action.into(),
            Action::PlayVideoWhenDownloaded(message.id.clone()).into(),
        ])
    } else {
        action.into()
    };
    let mut controls = column().push(
        button(
            model.tr(if matches!(media.state, MediaState::Failed(_)) {
                "Retry"
            } else {
                "Download"
            }),
            None,
        )
        .on_press_maybe(model.app.is_connected().then_some(press)),
    );
    if let MediaState::Failed(error) = &media.state {
        controls = controls.push(look::hint(
            model
                .tr("{error}. Click to retry.")
                .replace("{error}", error),
        ));
    }
    controls.into()
}

/// A picture as large as fits `height` and a bubble, in its own proportions
/// when they are known.
fn picture_widget<'a>(
    handle: widget::image::Handle,
    size: (Option<u32>, Option<u32>),
    height: f32,
) -> Element<'a> {
    const WIDEST: f32 = 340.0;
    let radius = [6.0; 4];
    let image = widget::image(handle)
        .content_fit(ContentFit::Cover)
        .border_radius(radius);
    if let (Some(wide), Some(high)) = size
        && wide > 0
        && high > 0
    {
        let (width, height) = fitted((wide as f32, high as f32), (WIDEST, height * 1.4));
        return image.width(width).height(height).into();
    }
    image.content_fit(ContentFit::Contain).height(height).into()
}

/// `size` scaled down, or up from a small one, to fit `most`.
fn fitted(size: (f32, f32), most: (f32, f32)) -> (f32, f32) {
    let scale = (most.0 / size.0).min(most.1 / size.1);
    ((size.0 * scale).max(48.0), (size.1 * scale).max(48.0))
}

pub(super) fn picture<'a>(
    model: &'a Model,
    message: &Message,
    media: &Media,
    card: Option<usize>,
    poster: Option<&[u8]>,
    height: f32,
) -> Element<'a> {
    if let Some(path) = &media.path {
        // Gone from the cache or damaged: the core forgets the file, and
        // fetches it again or offers to.
        if card.is_none() && !model.readable(path) {
            model.ask(Action::UnreadableMedia {
                chat: message.chat.clone(),
                message: message.id.clone(),
                path: path.clone(),
            });
        }
        let sticker = matches!(message.content, Content::Sticker { .. });
        let action = if sticker {
            Action::PreviewSticker(path.clone())
        } else {
            preview(message, path, card)
        };
        let animated = match &message.content {
            Content::Sticker { animated: true, .. } => Some(("sticker", path.as_path())),
            Content::Image {
                motion: Some(motion),
                ..
            } if model
                .app
                .motion_playing
                .as_ref()
                .is_some_and(|(chat, id)| chat == &message.chat && id == &message.id) =>
            {
                motion.path.as_deref().map(|path| ("motion", path))
            }
            _ => None,
        };
        let source = animated.map(|(kind, file)| (animation::name(model, message, kind), file));
        let handle = source
            .as_ref()
            .and_then(|(name, _)| model.frames.get(name))
            .map(|frame| frame.handle.clone())
            .unwrap_or_else(|| widget::image::Handle::from_path(path));
        let picture =
            widget::button::custom(picture_widget(handle, (media.width, media.height), height))
                .class(cosmic::theme::Button::Transparent)
                .name(model.tr(if sticker {
                    "Sticker"
                } else {
                    "Open in the viewer"
                }))
                .padding(0)
                .on_press(action.into())
                .into();
        return match source {
            Some((name, path)) => animation::visible(model, message, name, path, picture),
            None => picture,
        };
    }
    auto(
        model,
        message,
        media,
        card,
        column()
            .push_maybe(
                thumbnail(poster)
                    .map(|handle| picture_widget(handle, (media.width, media.height), height)),
            )
            .push(transfer(model, message, media, card, false))
            .into(),
    )
}

pub(super) fn document<'a>(
    model: &'a Model,
    message: &Message,
    media: &Media,
    name: &str,
    pages: Option<u32>,
) -> Element<'a> {
    let mut detail: Vec<_> = legacy::page_count(model.app.locale, pages)
        .into_iter()
        .collect();
    detail.push(util::bytes(media.size));
    let file = row()
        .push(look::symbol("text-x-generic-symbolic", 24))
        .push(
            column()
                .push(widget::text::body(name.to_owned()))
                .push(look::hint(detail.join(" · "))),
        );
    if let Some(path) = &media.path {
        widget::button::custom(file)
            .class(look::inset())
            .padding(10)
            .name(model.tr("Open file"))
            .on_press(Action::OpenFile(path.clone()).into())
            .into()
    } else {
        auto(
            model,
            message,
            media,
            None,
            column()
                .push(file)
                .push(transfer(model, message, media, None, false))
                .into(),
        )
    }
}

fn key(model: &Model, message: &Message) -> String {
    format!(
        "message-video:{}:{}:{}",
        model.app.account().id,
        message.chat,
        message.id
    )
}

/// Copies the video decoder's current image on update, before widgets borrow it.
pub fn settle(model: &mut Model) -> Task {
    let mut active = None;
    if let Some(chat) = model.app.open_chat.as_deref()
        && model.app.video_chat.as_deref() == Some(chat)
        && let Some(id) = model.app.video.message()
        && let Some(image) = model
            .app
            .video
            .session
            .as_ref()
            .and_then(|session| session.last_frame.clone())
    {
        let name = format!("message-video:{}:{chat}:{id}", model.app.account().id);
        if model.value("message-video-visible") == name {
            model.app.video.saw(id);
        }
        model.keep_frame(&name, &image);
        active = Some(name);
    }
    model
        .frames
        .retain(|name, _| !name.starts_with("message-video:") || active.as_ref() == Some(name));
    Task::none()
}

pub(super) fn video<'a>(
    model: &'a Model,
    message: &Message,
    media: &Media,
    seconds: Option<u32>,
    gif: bool,
    note: bool,
) -> Element<'a> {
    let status = (model.app.video_chat.as_deref() == Some(message.chat.as_str()))
        .then(|| model.app.video.status(&message.id))
        .flatten();
    let animation_name = animation::name(model, message, "gif");
    let frame_name = if gif {
        animation_name.clone()
    } else {
        key(model, message)
    };
    let poster = model
        .frames
        .get(&frame_name)
        .map(|frame| frame.handle.clone())
        .or_else(|| thumbnail(message.thumbnail.as_deref()));
    let mut body = column();
    let picture = poster.map(|handle| {
        picture_widget(
            handle,
            (media.width, media.height),
            if note { 160.0 } else { 200.0 },
        )
    });
    let Some(path) = &media.path else {
        return auto(
            model,
            message,
            media,
            None,
            body.push_maybe(picture)
                .push(transfer(model, message, media, None, !gif))
                .into(),
        );
    };
    let play = if gif {
        Action::OpenFile(path.clone())
    } else {
        Action::PlayVideo {
            message: message.id.clone(),
            path: path.clone(),
        }
    };
    let expand = Action::ExpandVideo {
        message: message.id.clone(),
        path: path.clone(),
    };
    if let Some(picture) = picture {
        let clickable = mouse_area(picture).on_press(play.clone().into());
        body = body.push(if gif {
            clickable
        } else {
            clickable.on_double_click(expand.clone().into())
        });
    }
    let playing = status
        .as_ref()
        .is_some_and(|status| status.state == video::State::Playing);
    let label = if gif {
        "Open file"
    } else if playing {
        "Pause"
    } else {
        "Play"
    };
    let mut controls = row().push(look::icon_button(
        play_icon(playing),
        model.tr(label),
        Event::Do(play),
    ));
    if gif {
        return animation::visible(
            model,
            message,
            animation_name,
            path,
            body.push(controls.push(look::hint(model.tr("GIF")))).into(),
        );
    }
    controls = controls.push(look::icon_button(
        "view-fullscreen-symbolic",
        model.tr("Fill the window"),
        Event::Do(expand),
    ));
    let active = status.is_some();
    if let Some(status) = status {
        let id = message.id.clone();
        body = body.push(
            widget::slider(0.0..=1.0, status.fraction(), move |fraction| {
                Action::SeekVideo {
                    message: id.clone(),
                    fraction,
                }
                .into()
            })
            .step(0.01_f32),
        );
        let muted = model.app.video.muted();
        controls = controls
            .push(look::icon_button(
                if muted {
                    "audio-volume-muted-symbolic"
                } else {
                    "audio-volume-high-symbolic"
                },
                model.tr(if muted { "Unmute" } else { "Mute" }),
                Event::Do(Action::ToggleVideoSound),
            ))
            .push(button(
                audio::speed_label(model.app.video.speed()),
                Some(Action::CycleVideoSpeed),
            ));
        body = body.push(look::hint(format!(
            "{} / {}",
            elapsed(status.position),
            elapsed(status.total)
        )));
    } else if let Some(seconds) = seconds {
        body = body.push(look::hint(util::duration(seconds)));
    }
    if !active {
        return body.push(controls).into();
    }
    let key = key(model, message);
    let show = crate::model::edit("show message video", {
        let key = key.clone();
        move |model| {
            model.values.insert("message-video-visible", key.clone());
        }
    });
    let hide = crate::model::edit("hide message video", {
        let key = key.clone();
        move |model| {
            if model.value("message-video-visible") == key {
                model.values.remove("message-video-visible");
            }
        }
    });
    cosmic::iced::widget::sensor(body.push(controls))
        .key(key)
        .on_show(move |_| show.clone())
        .on_hide(hide)
        .into()
}

fn elapsed(duration: std::time::Duration) -> String {
    util::duration(duration.as_secs() as u32)
}

fn play_icon(playing: bool) -> &'static str {
    if playing {
        "media-playback-pause-symbolic"
    } else {
        "media-playback-start-symbolic"
    }
}

pub(super) fn speed(model: &Model, message: &Message, speed: f32) -> Action {
    if model
        .app
        .chat(&message.chat)
        .is_some_and(|chat| chat.voice_speed.is_some())
    {
        Action::SetChatVoiceSpeed {
            chat: message.chat.clone(),
            speed: Some(speed),
        }
    } else {
        Action::SetVoiceSpeed(speed)
    }
}

pub(super) fn voice<'a>(
    model: &'a Model,
    message: &Message,
    media: &Media,
    seconds: Option<u32>,
    waveform: &[u8],
    voice_note: bool,
) -> Element<'a> {
    let mut body = column();
    if !voice_note {
        body = body.push(look::hint(model.tr("Audio")));
    }
    let Some(path) = &media.path else {
        return auto(
            model,
            message,
            media,
            None,
            body.push_maybe(seconds.map(|seconds| look::hint(util::duration(seconds))))
                .push(transfer(model, message, media, None, false))
                .into(),
        );
    };
    let status = model.app.player.status(&message.id);
    let playing = status.state == audio::State::Playing;
    let total = status.total.as_secs_f32();
    let fraction = if total > 0.0 {
        (status.position.as_secs_f32() / total).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bars = if waveform.is_empty() {
        model.app.player.bars(&message.id).unwrap_or_default()
    } else {
        waveform
    };
    let mut controls = row().push(look::icon_button(
        play_icon(playing),
        model.tr(if playing { "Pause" } else { "Play" }),
        (status.state != audio::State::Loading).then(|| {
            Action::PlayVoice {
                message: message.id.clone(),
                path: path.clone(),
            }
            .into()
        }),
    ));
    let duration = if status.state == audio::State::Idle {
        seconds.map(util::duration).unwrap_or_default()
    } else {
        elapsed(status.position)
    };
    controls = controls.push(look::hint(duration));
    let value = model.app.voice_speed_in(Some(&message.chat));
    let trigger = button(
        audio::speed_label(value),
        Some(speed(model, message, audio::next_cycled_speed(value))),
    );
    controls = controls.push(menu::context(
        trigger,
        audio::SPEEDS
            .into_iter()
            .map(|choice| {
                menu::choice(
                    audio::speed_label(choice),
                    choice == value,
                    speed(model, message, choice),
                )
            })
            .collect(),
    ));
    if voice_note {
        let sender = super::sender(model, message);
        controls = controls.push(look::avatar(model.avatar(&message.sender), &sender, 28.0));
    }
    let id = message.id.clone();
    let path = path.clone();
    body.push(controls)
        .push_maybe(waveform_widget(bars, fraction))
        .push(
            widget::slider(0.0..=1.0, fraction, move |fraction| {
                Action::SeekVoice {
                    message: id.clone(),
                    path: path.clone(),
                    fraction,
                }
                .into()
            })
            .step(0.01_f32),
        )
        .width(Length::Fixed(260.0))
        .into()
}

/// Bars use theme colours and are independent of the keyboard-operable slider.
fn waveform_widget<'a>(bars: &[u8], fraction: f32) -> Option<Element<'a>> {
    if bars.is_empty() {
        return None;
    }
    let max = f32::from(bars.iter().copied().max().unwrap_or(1).max(1));
    let mut wave = row().spacing(1).align_y(cosmic::iced::Alignment::Center);
    for (index, bar) in bars.iter().take(64).enumerate() {
        let played = (index as f32) < fraction * bars.len().min(64) as f32;
        let height = 2.0 + 18.0 * f32::from(*bar) / max;
        let class = cosmic::theme::Container::custom(move |theme| {
            let color = if played {
                theme.cosmic().accent_color().into()
            } else {
                look::dim(theme)
            };
            cosmic::iced::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(color)),
                ..Default::default()
            }
        });
        wave = wave.push(
            widget::container(widget::space())
                .width(Length::Fill)
                .height(height)
                .class(class),
        );
    }
    Some(wave.height(20).into())
}

pub(super) fn motion<'a>(
    model: &'a Model,
    message: &Message,
    motion: &Motion,
    sound: bool,
) -> Element<'a> {
    if motion.state == MediaState::Downloading {
        return look::hint(model.tr("Downloading…")).into();
    }
    let state = model.app.player.status(&message.id).state;
    let playing = if sound {
        state == audio::State::Playing
    } else {
        model
            .app
            .motion_playing
            .as_ref()
            .is_some_and(|(chat, id)| chat == &message.chat && id == &message.id)
    };
    let action = if sound {
        legacy::sound_action(&message.chat, &message.id, motion, state)
    } else {
        Action::ToggleMotion {
            chat: message.chat.clone(),
            message: message.id.clone(),
        }
    };
    look::icon_button(
        play_icon(playing),
        model.tr(if playing { "Pause" } else { "Play" }),
        Event::Do(action),
    )
}

pub(super) fn album<'a>(model: &'a Model, messages: &[&'a Message], place: Place) -> Element<'a> {
    let mut grid = column();
    for pair in messages.chunks(2) {
        let mut tiles = row();
        for message in pair {
            let Some(media) = message.content.media() else {
                continue;
            };
            let tile = if matches!(message.content, Content::Video { .. }) {
                video(model, message, media, None, false, false)
            } else {
                picture(
                    model,
                    message,
                    media,
                    None,
                    message.thumbnail.as_deref(),
                    108.0,
                )
            };
            tiles = tiles.push(
                widget::container(menu::context(
                    tile,
                    super::menus::items(model, message, None),
                ))
                .width(Length::Fill),
            );
        }
        grid = grid.push(tiles);
    }
    let mut files = Vec::new();
    let mut missing = Vec::new();
    let mut pending = false;
    for message in messages {
        let caption = match &message.content {
            Content::Image { caption, .. } | Content::Video { caption, .. } => caption.as_deref(),
            _ => None,
        };
        grid = grid.push_maybe(
            caption
                .filter(|caption| !caption.is_empty())
                .map(|caption| super::text(model, caption, &message.mentions)),
        );
        if let Some(media) = message.content.media() {
            if let Some(path) = &media.path {
                files.push((
                    path.clone(),
                    legacy::attachment_name(&message.content, message.timestamp, path),
                ));
            } else if media.state == MediaState::Downloading {
                pending = true;
            } else {
                missing.push(Event::Do(download(message, true, None)));
            }
        }
    }
    if !files.is_empty() {
        grid = grid.push(button(
            model.tr("Save all…"),
            Some(Action::SaveAttachments { files }),
        ));
    }
    if !missing.is_empty() {
        grid = grid.push(
            button(model.tr("Download all"), None)
                .on_press_maybe(model.app.is_connected().then_some(Event::Batch(missing))),
        );
    } else if pending {
        grid = grid.push(look::hint(model.tr("Downloading…")));
    }
    if let Some(last) = messages.last() {
        grid = grid.push(super::footer(model, last, true));
    }
    widget::container(grid)
        .width(Length::Fill)
        .max_width(if place.width > 0.0 {
            place.width
        } else {
            480.0
        })
        .padding(cosmic::theme::spacing().space_xs)
        .class(look::bubble(
            messages.first().is_some_and(|message| message.from_me),
            place.highlighted,
        ))
        .into()
}

#[cfg(test)]
mod tests {
    use super::fitted;

    #[test]
    fn pictures_keep_their_proportions() {
        assert_eq!(fitted((3400.0, 1700.0), (340.0, 300.0)), (340.0, 170.0));
        assert_eq!(fitted((1000.0, 3000.0), (340.0, 300.0)), (100.0, 300.0));
    }
}
