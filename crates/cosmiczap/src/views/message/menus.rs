//! Menus share the same action constructors as the transcript and viewer.

use super::{
    Action, ChatKind, Content, Delivery, Element, Event, Message, Model, info_action, legacy,
    marked,
};
use crate::menu::{self, Item};
use crate::model::toggle;
use cosmiczap_core::model::{MediaState, PinDuration};

pub(super) fn can_react(model: &Model, message: &Message) -> bool {
    model
        .app
        .chat(&message.chat)
        .is_some_and(|chat| chat.can_react())
        && !matches!(message.content, Content::Call { .. } | Content::Revoked)
}

fn react(message: &Message, emoji: &str) -> Action {
    Action::React {
        chat: message.chat.clone(),
        message: message.id.clone(),
        emoji: legacy::reaction_choice(legacy::own_reaction(message), emoji),
    }
}

pub(super) fn items(model: &Model, message: &Message, popup: Option<&str>) -> Vec<Item> {
    let chat = &message.chat;
    let id = &message.id;
    let send = |action| match popup {
        Some(name) => Event::Batch(vec![toggle(name), Event::Do(action)]),
        None => Event::Do(action),
    };
    let item = |label, icon, action| menu::item(model.tr(label), icon, send(action));
    if let Content::Call { group, .. } = message.content {
        let callback = match ChatKind::from_id(chat) {
            ChatKind::Group => cosmiczap_core::calls::group_calls_enabled(),
            ChatKind::Direct => !group,
            _ => false,
        };
        return if callback {
            vec![
                item(
                    "Voice call",
                    "call-start-symbolic",
                    Action::StartCall(chat.clone()),
                ),
                item(
                    "Video call",
                    "camera-video-symbolic",
                    Action::StartVideoCall(chat.clone()),
                ),
            ]
        } else {
            vec![menu::disabled(
                model.tr("Group calls happen on the phone"),
                "call-start-symbolic",
            )]
        };
    }
    let mut items = Vec::new();
    if can_react(model, message) {
        let mut reactions: Vec<Item> =
            legacy::quick_reactions(message, &model.app.settings.reaction_emoji)
                .into_iter()
                .map(|emoji| {
                    menu::choice(
                        emoji,
                        legacy::own_reaction(message) == Some(emoji),
                        send(react(message, emoji)),
                    )
                })
                .collect();
        reactions.push(item(
            "React with any emoji",
            "face-smile-symbolic",
            legacy::open_reaction_picker_action(chat, id, false),
        ));
        items.push(Item::Folder(model.tr("React").to_string(), reactions));
        items.push(Item::Divider);
    }
    if legacy::can_reply(&message.content) {
        items.push(item(
            "Reply",
            "mail-reply-sender-symbolic",
            Action::Reply(id.clone()),
        ));
    }
    if message.private_reply_recipient().is_some() {
        items.push(item(
            "Reply privately",
            "mail-reply-sender-symbolic",
            Action::ReplyPrivately {
                chat: chat.clone(),
                message: id.clone(),
            },
        ));
    }
    if !matches!(message.content, Content::Revoked) && !message.unsent_media() {
        let starred = marked(&model.app.stars, message);
        items.push(item(
            if starred { "Unstar" } else { "Star" },
            "starred-symbolic",
            Action::SetStar {
                chat: chat.clone(),
                message: id.clone(),
                starred: !starred,
            },
        ));
        let pin = |duration| Action::SetMessagePinned {
            chat: chat.clone(),
            message: id.clone(),
            duration,
        };
        if marked(&model.app.pins, message) {
            items.push(item("Unpin message", "pin-symbolic", pin(None)));
        } else {
            items.push(Item::Folder(
                model.tr("Pin message"),
                PinDuration::ALL
                    .into_iter()
                    .map(|duration| {
                        menu::item(
                            legacy::pin_duration_label(model.app.locale, duration),
                            "pin-symbolic",
                            send(pin(Some(duration))),
                        )
                    })
                    .collect(),
            ));
        }
    }
    if cosmiczap_core::app::can_forward(message) {
        items.push(item(
            "Forward",
            "mail-forward-symbolic",
            legacy::forward_action(chat, id),
        ));
    }
    if message.content.gallery_kind().is_some()
        && let Some(path) = message
            .content
            .media()
            .and_then(|media| media.path.as_ref())
        && cosmiczap_core::image_preview::can_view(path)
    {
        items.push(item(
            "Open in the viewer",
            "view-fullscreen-symbolic",
            super::media::preview(message, path, None),
        ));
    }
    if cosmiczap_core::app::can_select(&message.content) {
        items.push(item(
            "Select",
            "object-select-symbolic",
            Action::SelectMessage(id.clone()),
        ));
    }
    super::cards::menu_items(model, message, send, &mut items);
    if let Some(quote) = &message.quoted {
        items.push(item(
            "Go to replied message",
            "mail-reply-sender-symbolic",
            legacy::quote_key_action(quote),
        ));
    }
    if !message.from_me
        && model
            .app
            .chat(chat)
            .is_some_and(legacy::shows_sender_pictures)
    {
        items.push(menu::item(
            model.tr("Info about {name}").replace(
                "{name}",
                super::sender(model, message).trim_start_matches('~'),
            ),
            "dialog-information-symbolic",
            send(Action::OpenInfo(message.sender.clone())),
        ));
    }
    if let Some(body) = legacy::copyable_text(&message.content) {
        let links: Vec<_> = cosmiczap_core::markup::links(&body)
            .into_iter()
            .filter(|url| !url.starts_with("tel:"))
            .map(|url| {
                url.strip_prefix("mailto:")
                    .map(str::to_owned)
                    .unwrap_or(url)
            })
            .map(|url| {
                menu::item(
                    url.clone(),
                    "edit-copy-symbolic",
                    send(Action::CopyText(url)),
                )
            })
            .collect();
        if !links.is_empty() {
            items.push(Item::Folder(model.tr("Copy link"), links));
        }
        items.push(item(
            "Copy text",
            "edit-copy-symbolic",
            Action::CopyText(cosmiczap_core::markup::plain(
                &body,
                &model.app.mention_list(message),
            )),
        ));
    }
    if model.app.can_edit(message) {
        items.push(item(
            "Edit",
            "document-edit-symbolic",
            Action::Edit(id.clone()),
        ));
    }
    if legacy::revoke_blocker(
        message,
        cosmiczap_core::util::now(),
        model.app.moderates(chat),
    )
    .is_none()
    {
        items.push(item(
            "Delete for everyone",
            "edit-delete-symbolic",
            legacy::delete_for_everyone_action(chat, id),
        ));
    }
    items.push(item(
        "Delete for me",
        "edit-delete-symbolic",
        legacy::delete_for_me_action(chat, id),
    ));
    if let Some(media) = message.content.media() {
        if let Some(path) = &media.path {
            if matches!(message.content, Content::Sticker { .. })
                && path.extension().is_none_or(|ext| ext != "was")
            {
                items.push(item(
                    "Add to favorites",
                    "starred-symbolic",
                    Action::SaveSticker(path.clone()),
                ));
            }
            let video = matches!(message.content, Content::Video { .. });
            items.push(item(
                if matches!(message.content, Content::Video { gif: false, .. }) {
                    "Open in system player"
                } else {
                    "Open file"
                },
                "document-open-symbolic",
                Action::OpenFile(path.clone()),
            ));
            if matches!(message.content, Content::Image { .. }) {
                items.push(item(
                    "Copy image",
                    "edit-copy-symbolic",
                    Action::CopyImage(path.clone()),
                ));
            }
            if video {
                items.push(item(
                    "Copy video",
                    "edit-copy-symbolic",
                    Action::CopyFile(path.clone()),
                ));
            }
            items.push(item(
                "Save as…",
                "document-save-as-symbolic",
                Action::SaveAttachmentAs {
                    path: path.clone(),
                    name: legacy::attachment_name(&message.content, message.timestamp, path),
                },
            ));
            items.push(item(
                "Show in folder",
                "folder-open-symbolic",
                Action::ShowFileInFolder {
                    chat: chat.clone(),
                    message: id.clone(),
                    path: path.clone(),
                },
            ));
            if matches!(message.content, Content::Audio { .. }) {
                let speed = model.app.voice_speed_in(Some(chat));
                items.push(Item::Folder(
                    model.tr("Playback speed. Right-click for every speed."),
                    cosmiczap_core::audio::SPEEDS
                        .into_iter()
                        .map(|choice| {
                            menu::choice(
                                cosmiczap_core::audio::speed_label(choice),
                                choice == speed,
                                send(super::media::speed(model, message, choice)),
                            )
                        })
                        .collect(),
                ));
            }
        } else if media.state == MediaState::Downloading {
            items.push(menu::disabled(
                model.tr("Downloading…"),
                "folder-download-symbolic",
            ));
        } else {
            items.push(item(
                "Download",
                "folder-download-symbolic",
                super::media::download(message, true, None),
            ));
        }
    }
    items.push(Item::Divider);
    if legacy::has_message_info(message) {
        items.push(item(
            "Message info",
            "dialog-information-symbolic",
            info_action(message),
        ));
    }
    items.push(
        if model.app.is_connected()
            && !matches!(message.status, Delivery::Pending | Delivery::Failed)
        {
            item(
                "Reload earlier messages",
                "view-refresh-symbolic",
                Action::ReloadHistory {
                    chat: chat.clone(),
                    message: id.clone(),
                },
            )
        } else {
            menu::disabled(model.tr("Reload earlier messages"), "view-refresh-symbolic")
        },
    );
    items.push(item(
        "Copy message ID",
        "edit-copy-symbolic",
        Action::CopyText(id.clone()),
    ));
    items
}

pub(super) fn reactions<'a>(model: &'a Model, message: &'a Message) -> Option<Element<'a>> {
    let groups = legacy::reaction_groups(message);
    if groups.is_empty() {
        return None;
    }
    let name = format!("reactions:{}:{}", message.chat, message.id);
    let summary = format!(
        "{} {}",
        groups
            .iter()
            .take(3)
            .map(|(emoji, _)| *emoji)
            .collect::<Vec<_>>()
            .join(" "),
        message.reactions.len()
    );
    let trigger = super::button(summary, None).on_press(toggle(&name));
    Some(menu::button(model, &name, trigger, || {
        let mut items = Vec::new();
        for (emoji, people) in groups {
            let label = format!("{emoji} {}", people.len());
            let action = |emoji| Event::Batch(vec![toggle(&name), react(message, emoji).into()]);
            items.push(if can_react(model, message) {
                menu::choice(
                    label,
                    legacy::own_reaction(message) == Some(emoji),
                    action(emoji),
                )
            } else {
                menu::disabled(label, "face-smile-symbolic")
            });
            for person in people {
                let who = if person.from_me {
                    model.tr("You")
                } else {
                    model.app.display_name(&person.sender)
                };
                items.push(if person.from_me && can_react(model, message) {
                    menu::item(who, "list-remove-symbolic", action(emoji))
                } else {
                    menu::disabled(who, "avatar-default-symbolic")
                });
            }
        }
        items
    }))
}
