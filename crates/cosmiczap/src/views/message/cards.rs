//! Message cards keep protocol identities in the actions, separate from labels.

use super::{
    Action, ChatKind, Content, Dialog, Element, Event, Message, Model, button, column, legacy,
    media, row, text,
};
use crate::{look, menu};
use cosmic::iced::Length;
use cosmic::widget;
use cosmiczap_core::{
    geo::{self, Spot},
    model::{InteractiveAction, InteractiveButton, InteractiveCard, OnceMedia, PollState},
    util,
};

pub(super) fn body<'a>(model: &'a Model, message: &'a Message) -> Element<'a> {
    let formatted = |body: &str| text(model, body, &message.mentions);
    let mut body = column();
    let poster = message.thumbnail.as_deref();
    match &message.content {
        Content::Text { text, preview } => {
            if let Some(preview) = preview {
                let mut card = column().push_maybe(media::thumbnail(poster).map(|handle| {
                    widget::image(handle)
                        .content_fit(cosmic::iced::ContentFit::Cover)
                        .border_radius([6.0; 4])
                        .height(120)
                        .width(300)
                }));
                card = card
                    .push_maybe(
                        preview
                            .title
                            .as_ref()
                            .map(|title| widget::text::heading(title.as_str())),
                    )
                    .push_maybe(
                        preview
                            .description
                            .as_ref()
                            .map(|description| look::hint(description.as_str())),
                    )
                    .push(look::hint(
                        preview
                            .url
                            .split("://")
                            .last()
                            .unwrap_or(&preview.url)
                            .split('/')
                            .next()
                            .unwrap_or_default(),
                    ));
                body = body.push(
                    widget::button::custom(card.max_width(320))
                        .class(look::inset())
                        .padding(8)
                        .name(preview.url.clone())
                        .on_press(Action::OpenUrl(preview.url.clone()).into()),
                );
            }
            body.push(formatted(text)).into()
        }
        Content::Interactive { text, card } => {
            let Some(card) = card else {
                return formatted(text);
            };
            if let Some(image) = &card.image {
                body = body.push(media::picture(model, message, image, None, poster, 190.0));
            } else if let Some(document) = &card.document {
                body = body.push(media::document(
                    model,
                    message,
                    &document.media,
                    &document.file_name,
                    document.pages,
                ));
            }
            if !card.body.is_empty() {
                body = body.push(formatted(&card.body));
            } else if card.image.is_none() && card.document.is_none() && card.carousel.is_empty() {
                body = body.push(widget::text(model.tr("Interactive message")));
            }
            if !card.carousel.is_empty() {
                let mut strip = row().align_y(cosmic::iced::Alignment::Start);
                for (index, child) in card.carousel.iter().enumerate() {
                    let mut tile = column();
                    if let Some(image) = &child.image {
                        tile = tile.push(media::picture(
                            model,
                            message,
                            image,
                            Some(index),
                            child.thumbnail.as_deref(),
                            130.0,
                        ));
                    }
                    if !child.body.is_empty() {
                        tile = tile.push(formatted(&child.body));
                    }
                    strip = strip.push(
                        widget::container(tile.push(interactive(
                            model,
                            message,
                            child,
                            Some(index),
                        )))
                        .width(208)
                        .padding(cosmic::theme::spacing().space_xs)
                        .class(cosmic::theme::Container::Card),
                    );
                }
                body = body.push(widget::scrollable::horizontal(strip));
            }
            body.into()
        }
        Content::Image {
            caption,
            media: image,
            motion,
        } => body
            .push(media::picture(model, message, image, None, poster, 220.0))
            .push_maybe(
                motion
                    .as_ref()
                    .map(|motion| media::motion(model, message, motion, false)),
            )
            .push_maybe(caption.as_deref().map(formatted))
            .into(),
        Content::Sticker {
            media: image,
            audio,
            ..
        } => body
            .push(media::picture(model, message, image, None, poster, 136.0))
            .push_maybe(
                audio
                    .as_ref()
                    .map(|audio| media::motion(model, message, audio, true)),
            )
            .into(),
        Content::Video {
            media: video,
            caption,
            seconds,
            gif,
            note,
        } => body
            .push(media::video(model, message, video, *seconds, *gif, *note))
            .push_maybe(caption.as_deref().map(formatted))
            .into(),
        Content::Audio {
            media: audio,
            seconds,
            waveform,
            voice_note,
        } => media::voice(model, message, audio, *seconds, waveform, *voice_note),
        Content::Document {
            media: file,
            file_name,
            pages,
            caption,
        } => body
            .push(media::document(model, message, file, file_name, *pages))
            .push_maybe(caption.as_deref().map(formatted))
            .into(),
        Content::Location {
            latitude,
            longitude,
            name,
            address,
        } => {
            let spot = Spot {
                latitude: *latitude,
                longitude: *longitude,
            };
            location(
                model,
                message,
                spot,
                name.clone().unwrap_or_else(|| model.tr("Location")),
                Some(address.clone().unwrap_or_else(|| spot.text())),
                None,
            )
        }
        Content::LiveLocation {
            latitude,
            longitude,
            accuracy_m,
            speed_mps,
            updated,
            newer_on_phone,
            ..
        } => {
            let over = message
                .content
                .live_location_over(message.timestamp, util::now());
            let spot = Spot {
                latitude: *latitude,
                longitude: *longitude,
            };
            let detail = (!over).then(|| {
                let at = if *updated > 0 {
                    *updated
                } else {
                    message.timestamp
                };
                let mut parts = vec![
                    model
                        .tr("Updated {time}")
                        .replace("{time}", &util::clock(at)),
                ];
                if let Some(speed) = speed_mps.filter(|speed| *speed >= 0.5) {
                    parts.push(format!("{:.0} km/h", speed * 3.6));
                }
                if let Some(accuracy) = accuracy_m {
                    parts.push(format!("±{accuracy} m"));
                }
                parts.join(" · ")
            });
            let note = (!over && *newer_on_phone)
                .then(|| model.tr("Open WhatsApp on your phone to follow it."));
            location(
                model,
                message,
                spot,
                model.tr(if over {
                    "Live location ended"
                } else {
                    "Live location"
                }),
                detail,
                note,
            )
        }
        Content::Contact {
            display_name,
            vcard,
        } => contact(model, display_name, vcard),
        Content::GroupInvitation {
            name,
            expires,
            missing_join_fields,
            caption,
        } => {
            let picture = media::thumbnail(poster).map_or_else(
                || look::symbol("system-users-symbolic", 32),
                |handle| {
                    Element::from(
                        widget::image(handle)
                            .width(42)
                            .height(42)
                            .border_radius([21.0; 4]),
                    )
                },
            );
            body = body.push(
                row().push(picture).push(
                    column()
                        .push_maybe(name.as_deref().map(widget::text::heading))
                        .push(look::hint(model.tr("WhatsApp group invite"))),
                ),
            );
            if let Some(action) = invitation(message) {
                body = body.push(button(model.tr("View invite"), Some(action)));
            } else if expires.is_some_and(|until| until <= util::now()) {
                body = body.push(look::hint(model.tr("Invite expired")));
            } else if expires.is_none() || *missing_join_fields {
                body = body.push(look::hint(model.tr("Invite unavailable")));
            }
            body.push_maybe(caption.as_deref().map(formatted)).into()
        }
        Content::StickerPack {
            name,
            publisher,
            count,
            caption,
        } => {
            let count_label = plural(model, "{} sticker", "{} stickers", *count);
            body.push(widget::text::heading(name.as_str()))
                .push(look::hint(if publisher.trim().is_empty() {
                    count_label
                } else {
                    format!("{publisher} · {count_label}")
                }))
                .push_maybe(caption.as_deref().map(widget::text::body))
                .push(button(
                    model.tr("View stickers"),
                    Some(Action::ViewStickerPack(message.id.clone())),
                ))
                .into()
        }
        Content::Poll {
            question,
            options,
            state,
        } => poll(model, message, question, options, state),
        Content::Call { .. } => {
            let Some(call) = cosmiczap_core::ui::calls::Entry::of(message) else {
                return body.into();
            };
            row()
                .push(look::symbol(
                    if call.video {
                        "camera-video-symbolic"
                    } else if call.status.is_bad() {
                        "call-stop-symbolic"
                    } else {
                        "call-start-symbolic"
                    },
                    24,
                ))
                .push(
                    body.push(widget::text::heading(call.title(model.app.locale)))
                        .push_maybe(call.detail(model.app.locale).map(look::hint)),
                )
                .into()
        }
        Content::Revoked => notice(
            "action-unavailable-symbolic",
            model.tr("This message was deleted"),
        ),
        Content::PhoneOnly {
            live_location: true,
            ..
        } => body
            .push(widget::text::heading(model.tr("Live location")))
            .push(look::hint(
                model.tr("Open WhatsApp on your phone to follow it."),
            ))
            .into(),
        Content::PhoneOnly {
            view_once, once, ..
        } => notice(
            "phone-symbolic",
            model.tr(match once {
                Some(OnceMedia::Photo) => {
                    "View once photo. For your privacy, it opens only on your phone."
                }
                Some(OnceMedia::Video) => {
                    "View once video. For your privacy, it opens only on your phone."
                }
                Some(OnceMedia::Voice) => {
                    "View once voice message. For your privacy, it opens only on your phone."
                }
                Some(OnceMedia::Audio) => {
                    "View once audio. For your privacy, it opens only on your phone."
                }
                None if *view_once => {
                    "View once message. For your privacy, it opens only on your phone."
                }
                None => "This message can only be seen on your phone.",
            }),
        ),
        Content::Unsupported { what } => notice(
            "dialog-warning-symbolic",
            model.tr("Unsupported: {what}").replace(
                "{what}",
                &cosmiczap_core::model::unsupported_kind(model.app.locale, what),
            ),
        ),
        Content::DisappearingTimer { .. } => body.into(), // The transcript draws this as a system row.
    }
}

fn notice<'a>(icon: &'static str, label: String) -> Element<'a> {
    row()
        .push(look::symbol(icon, 16))
        .push(look::hint(label))
        .into()
}

fn location<'a>(
    model: &'a Model,
    message: &'a Message,
    spot: Spot,
    title: String,
    detail: Option<String>,
    note: Option<String>,
) -> Element<'a> {
    column()
        .push_maybe(
            media::thumbnail(message.thumbnail.as_deref())
                .map(|handle| widget::image(handle).width(Length::Fill).height(135)),
        )
        .push(widget::text::heading(title))
        .push_maybe(detail.map(look::hint))
        .push_maybe(note.map(look::hint))
        .push(button(
            model.tr("Open in a map"),
            Some(Action::OpenUrl(geo::map_url(spot))),
        ))
        .into()
}

fn contact<'a>(model: &'a Model, display_name: &'a str, vcard: &str) -> Element<'a> {
    let Some(contact) = legacy::shared_contact_details(vcard, display_name) else {
        return notice("avatar-default-symbolic", display_name.to_owned());
    };
    let mut body = column()
        .push(widget::text::heading(contact.name.clone()))
        .push(look::hint(legacy::shared_contact_number(&contact)));
    if let Some(account) = contact.account {
        let id = format!("{account}@s.whatsapp.net");
        let mut actions = row();
        if !model.app.contacts.contains_key(&id) {
            let (first, last) = util::editor_names(&contact.name, contact.first_name.as_deref());
            actions = actions.push(button(
                model.tr("Add"),
                Some(Action::NewContact {
                    phone: format!("+{account}"),
                    first,
                    last,
                    to_phone: None,
                }),
            ));
        }
        body = body.push(actions.push(button(
            model.tr("Chat"),
            Some(Action::StartChat {
                id,
                name: contact.name,
                dismiss_dialog: true,
            }),
        )));
    }
    body.into()
}

fn invitation(message: &Message) -> Option<Action> {
    let Content::GroupInvitation {
        expires: Some(until),
        missing_join_fields: false,
        ..
    } = message.content
    else {
        return None;
    };
    (until > util::now()
        && !message.from_me
        && !message.forwarded
        && !message.edited
        && ChatKind::from_id(&message.chat) == ChatKind::Direct)
        .then(|| Action::ViewGroupInvitation {
            chat: message.chat.clone(),
            id: message.id.clone(),
        })
}

pub(super) fn plural(model: &Model, one: &'static str, many: &'static str, count: u32) -> String {
    cosmiczap_core::i18n::ngettext(model.app.locale, one, many, count)
        .replace("{}", &count.to_string())
}

fn poll<'a>(
    model: &'a Model,
    message: &'a Message,
    question: &'a str,
    options: &'a [String],
    state: &PollState,
) -> Element<'a> {
    let online = model.app.is_connected();
    let pending = model
        .app
        .poll_voting
        .contains(&(message.chat.clone(), message.id.clone()));
    let mut ballot = column()
        .push(widget::text::heading(question))
        .push(look::hint(model.tr(if state.selectable == 1 {
            "Select one answer"
        } else {
            "Select answers"
        })));
    for (index, option) in options.iter().enumerate() {
        let count = state.counts.get(index).copied().unwrap_or_default();
        let selected = state.selected.contains(&index);
        let label = format!("{option} · {count}");
        let checkbox = widget::checkbox(selected).label(label);
        let checkbox = if online
            && state.can_vote
            && !pending
            && let Some(choices) = cosmiczap_core::ui::polls::selection_after_click(state, index)
        {
            let action = Action::VotePoll {
                chat: message.chat.clone(),
                message: message.id.clone(),
                choices,
            };
            checkbox.on_toggle(move |_| action.clone().into())
        } else {
            checkbox
        };
        ballot = ballot.push(checkbox).push(widget::determinate_linear(
            (count as f32 / state.voters.max(1) as f32).min(1.0),
        ));
    }
    let detail = if pending {
        model.tr("Sending vote…")
    } else if state.refresh_failed {
        model.tr("Waiting for your phone · earlier votes may be missing")
    } else if state.refreshing && !state.history_complete {
        model.tr("Loading earlier votes from your phone…")
    } else if !state.history_complete {
        model.tr("Earlier votes have not been loaded yet")
    } else {
        plural(model, "{} voter", "{} voters", state.voters as u32)
    };
    let ballot = ballot
        .push(look::hint(detail))
        .push_maybe(if !state.can_vote {
            Some(look::hint(
                model.tr("Voting key unavailable · use your phone"),
            ))
        } else if !online {
            Some(look::hint(model.tr("Reconnect to vote")))
        } else {
            None
        });
    if online && state.refresh_needed && !state.refreshing {
        let action = Action::RefreshPoll {
            chat: message.chat.clone(),
            message: message.id.clone(),
        };
        cosmic::iced::widget::sensor(ballot)
            .key((
                model.app.account().id.clone(),
                message.chat.clone(),
                message.id.clone(),
            ))
            .on_show(move |_| {
                crate::model::edit("visible poll", {
                    let action = action.clone();
                    move |model| model.ask(action.clone())
                })
            })
            .into()
    } else {
        ballot.into()
    }
}

pub(super) fn footer<'a>(model: &'a Model, message: &'a Message) -> Option<Element<'a>> {
    match &message.content {
        Content::Poll { state, .. } => Some(
            button(
                model.tr("Show votes"),
                (state.voters > 0).then(|| {
                    Action::ShowDialog(Dialog::PollResults {
                        chat: message.chat.clone(),
                        message: message.id.clone(),
                    })
                }),
            )
            .into(),
        ),
        Content::Interactive {
            card: Some(card), ..
        } => Some(interactive(model, message, card, None)),
        _ => None,
    }
}

fn interactive<'a>(
    model: &Model,
    message: &Message,
    card: &InteractiveCard,
    child: Option<usize>,
) -> Element<'a> {
    let mut body = column();
    for (index, option) in card.buttons.iter().enumerate() {
        let action = option_action(model, message, option, index, child);
        let (action, hint) = match action {
            Ok(action) => (
                Some(action),
                match &option.action {
                    _ if option.url.is_some() => option.url.clone(),
                    InteractiveAction::Copy(_) => Some(model.tr("Copy code")),
                    InteractiveAction::Reply => Some(
                        model
                            .tr("Send reply: {label}")
                            .replace("{label}", &option.label),
                    ),
                    _ => None,
                },
            ),
            Err(reason) => (None, Some(reason)),
        };
        let button = button(option.label.clone(), action).width(Length::Fill);
        body = body.push(if let Some(hint) = hint {
            Element::from(widget::tooltip(
                button,
                widget::text(hint),
                widget::tooltip::Position::Bottom,
            ))
        } else {
            button.into()
        });
    }
    body.push_maybe(
        card.needs_phone
            .then(|| look::hint(model.tr("More content in WhatsApp Web or on your phone"))),
    )
    .into()
}

fn option_action(
    model: &Model,
    message: &Message,
    option: &InteractiveButton,
    button: usize,
    child: Option<usize>,
) -> Result<Action, String> {
    if let Some(url) = &option.url {
        return Ok(Action::OpenUrl(url.clone()));
    }
    if let InteractiveAction::Copy(code) = &option.action {
        return Ok(Action::CopyText(code.clone()));
    }
    let id = child.map_or_else(
        || message.id.clone(),
        |child| format!("{}-card-{child}", message.id),
    );
    let chat = &message.chat;
    let reason = if matches!(&option.action, InteractiveAction::Unavailable) {
        "Open this option in WhatsApp Web or on your phone"
    } else if model
        .app
        .interactive_sending
        .contains(&(chat.clone(), id.clone()))
    {
        "Sending reply…"
    } else if !model.app.is_connected() {
        "Connect to WhatsApp to reply"
    } else if !model.app.chat(chat).is_some_and(|chat| chat.can_send()) {
        "This conversation is read-only"
    } else if message.from_me {
        "Reply options are for the recipient"
    } else if message.edited {
        "Open this option in WhatsApp Web or on your phone"
    } else {
        return Ok(match option.action {
            InteractiveAction::Select(_) => Action::ShowDialog(Dialog::InteractiveList {
                chat: chat.clone(),
                message: id,
                button,
            }),
            _ => Action::ReplyInteractive {
                chat: chat.clone(),
                message: id,
                button,
                choice: None,
            },
        });
    };
    Err(model.tr(reason))
}

pub(super) fn menu_items(
    model: &Model,
    message: &Message,
    press: impl Fn(Action) -> Event,
    items: &mut Vec<menu::Item>,
) {
    if let Some(action) = invitation(message) {
        items.push(menu::item(
            model.tr("View invite"),
            "system-users-symbolic",
            press(action),
        ));
    }
    let Content::Interactive {
        card: Some(card), ..
    } = &message.content
    else {
        return;
    };
    for (child, card) in std::iter::once((None, card.as_ref())).chain(
        card.carousel
            .iter()
            .enumerate()
            .map(|(i, card)| (Some(i), card)),
    ) {
        for (index, option) in card.buttons.iter().enumerate() {
            let label = child.map_or_else(
                || option.label.clone(),
                |child| {
                    model
                        .tr("Card {number}: {button}")
                        .replace("{number}", &(child + 1).to_string())
                        .replace("{button}", &option.label)
                },
            );
            items.push(match option_action(model, message, option, index, child) {
                Ok(action) => menu::item(label, "go-next-symbolic", press(action)),
                Err(reason) => menu::disabled(
                    model
                        .tr("{option}, unavailable: {reason}")
                        .replace("{option}", &label)
                        .replace("{reason}", &reason),
                    "action-unavailable-symbolic",
                ),
            });
        }
    }
}
