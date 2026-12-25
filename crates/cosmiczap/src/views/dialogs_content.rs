//! Dialogs that inspect archived messages or compose their attachments.

use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmiczap_core::model::{
    Action, ChatKind, Content, Delivery, Dialog, InteractiveAction, Recipient,
};

use super::{Body, action_dialog, body, button, close_after, surface};
use crate::look;
use crate::model::{Element, Model, edit};

pub(super) fn export<'a>(model: &'a Model, chat: &str, include_media: bool) -> Element<'a> {
    let busy = model.app.chat_export.is_some();
    let id = chat.to_owned();
    let mut rows = body()
        .push_maybe(model.app.chat(chat).map(|chat| widget::text::heading(model.app.chat_title(chat))))
        .push(widget::text::body(model.tr("Save all messages stored on this computer. Missing history and attachments will not be downloaded.")))
        .push(widget::text::body(model.tr("Exported files are not encrypted. Locked chats cannot be exported.")))
        .push(widget::toggler(include_media).label(model.tr("Include downloaded attachments (ZIP)")).width(Length::Fill)
            .on_toggle_maybe((!busy).then_some(move |include_media| Action::ShowDialog(Dialog::ExportChat {
                chat: id.clone(), include_media,
            }).into())));
    if let Some((_, counts)) = model.app.chat_export {
        rows = rows
            .push(super::super::login::busy(model.tr("Exporting…")))
            .push(look::hint(
                model
                    .tr("{messages} messages, {files} attachments; {missing} unavailable")
                    .replace("{messages}", &counts.messages.to_string())
                    .replace("{files}", &counts.files.to_string())
                    .replace("{missing}", &counts.missing.to_string()),
            ));
    }
    action_dialog(
        model,
        "Export chat",
        rows,
        "Export…",
        (!busy).then(|| {
            Action::ExportChat {
                chat: chat.to_owned(),
                include_media,
            }
            .into()
        }),
    )
}

pub(super) fn poll<'a>(model: &'a Model, chat: &str) -> Element<'a> {
    let app = &model.app;
    let draft = &app.poll_draft;
    let mut rows = body()
        .push(widget::text::heading(model.tr("Question")))
        .push(
            widget::text_input(model.tr("Ask a question"), draft.question.as_str()).on_input(
                |value| {
                    edit("poll question", move |model| {
                        model.app.poll_draft.question = value.chars().take(255).collect();
                    })
                },
            ),
        )
        .push(widget::text::heading(model.tr("Answers")));
    for (index, answer) in draft.options.iter().enumerate() {
        let input = widget::text_input(
            model
                .tr("Answer {index}")
                .replace("{index}", &(index + 1).to_string()),
            answer.as_str(),
        )
        .on_input(move |value| {
            edit("poll answer", move |model| {
                if let Some(answer) = model.app.poll_draft.options.get_mut(index) {
                    *answer = value.chars().take(100).collect();
                }
            })
        });
        let mut row = widget::row::with_capacity(2)
            .push(input)
            .align_y(Alignment::Center);
        if draft.options.len() > 2 {
            row = row.push(look::icon_button(
                "list-remove-symbolic",
                model.tr("Remove answer"),
                edit("remove poll answer", move |model| {
                    let options = &mut model.app.poll_draft.options;
                    if options.len() > 2 && index < options.len() {
                        options.remove(index);
                    }
                }),
            ));
        }
        rows = rows.push(row);
    }
    if draft.options.len() < 12 {
        rows = rows.push(button(
            model,
            "Add answer",
            edit("add poll answer", |model| {
                if model.app.poll_draft.options.len() < 12 {
                    model.app.poll_draft.options.push(String::new());
                }
            }),
        ));
    }
    rows = rows.push(
        widget::toggler(draft.multiple)
            .label(model.tr("Allow multiple answers"))
            .width(Length::Fill)
            .on_toggle(|value| {
                edit("allow multiple poll answers", move |model| {
                    model.app.poll_draft.multiple = value
                })
            }),
    );
    let submit = match draft.validated() {
        Ok(draft) if app.is_connected() && !app.poll_creating => Some(
            Action::CreatePoll {
                chat: chat.to_owned(),
                draft,
            }
            .into(),
        ),
        Err(error) => {
            rows = rows.push(look::hint(error.said(app.locale)));
            None
        }
        Ok(_) => None,
    };
    action_dialog(
        model,
        "Create poll",
        rows,
        if app.poll_creating {
            "Sending…"
        } else {
            "Send poll"
        },
        submit,
    )
}

pub(super) fn location<'a>(model: &'a Model, chat: &str) -> Element<'a> {
    let app = &model.app;
    let mut rows = body().push(
        widget::text_input(
            model.tr("Paste a map link or coordinates"),
            app.location_draft.as_str(),
        )
        .on_input(|value| {
            edit("location draft", move |model| {
                model.app.location_draft = value.chars().take(2048).collect()
            })
        }),
    );
    let here = cosmiczap_core::geo::spot(&app.location_draft);
    if let Some(here) = here {
        rows = rows.push(widget::text::body(here.text())).push(button(
            model,
            "Open in a map",
            Action::OpenUrl(cosmiczap_core::geo::map_url(here)),
        ));
    } else if !app.location_draft.trim().is_empty() {
        rows = rows.push(look::hint(model.tr(
            if cosmiczap_core::geo::is_short_link(&app.location_draft) {
                "Short links only open online. Paste the full map link or the coordinates."
            } else {
                "That is not a location."
            },
        )));
    }
    let action = here.filter(|_| app.is_connected()).map(|here| {
        Action::SendLocation {
            chat: chat.to_owned(),
            latitude: here.latitude,
            longitude: here.longitude,
            quoting: app.reply_to.clone(),
        }
        .into()
    });
    action_dialog(model, "Send location", rows, "Send", action)
}

pub(super) fn poll_results<'a>(model: &'a Model, chat: &str, id: &str) -> Element<'a> {
    let app = &model.app;
    let mut rows = body();
    if let Some(Content::Poll {
        question,
        options,
        state,
    }) = app
        .conversations
        .get(chat)
        .and_then(|c| c.message(id))
        .map(|message| &message.content)
    {
        rows = rows.push(widget::text::heading(question.as_str()));
        if !state.history_complete {
            rows = rows.push(look::hint(model.tr(
                "Earlier votes may still be missing. Results update as they arrive.",
            )));
        }
        for (index, option) in options.iter().enumerate() {
            let count = state.counts.get(index).copied().unwrap_or_default();
            rows = rows
                .push(widget::divider::horizontal::light())
                .push(widget::text::heading(option.as_str()))
                .push(look::hint(
                    cosmiczap_core::i18n::ngettext(app.locale, "{} vote", "{} votes", count as u32)
                        .replace("{}", &count.to_string()),
                ));
            let mut shown = 0;
            for voter in state
                .votes
                .iter()
                .filter(|vote| vote.choices.contains(&index))
            {
                shown += 1;
                rows = rows.push(identity(
                    model,
                    &voter.id,
                    voter.name.clone(),
                    Some(voter.timestamp),
                ));
            }
            if !state.hide_voter_names && shown < count {
                rows = rows.push(look::hint(
                    model.tr("Participant details are not available yet"),
                ));
            }
        }
    } else {
        rows = rows.push(look::hint(model.tr("This poll is no longer available.")));
    }
    surface(model, model.tr("Poll results"), rows, "Close")
}

pub(super) fn interactive<'a>(
    model: &'a Model,
    chat: &str,
    id: &str,
    button: usize,
) -> Element<'a> {
    let app = &model.app;
    let message = app.conversations.get(chat).and_then(|c| c.message(id));
    let selected = message.and_then(|message| match &message.content {
        Content::Interactive {
            card: Some(card), ..
        } => card.buttons.get(button),
        _ => None,
    });
    let title = selected
        .map(|choice| choice.label.clone())
        .unwrap_or_else(|| model.tr("Choose an option"));
    let mut rows = body();
    if let Some(InteractiveAction::Select(options)) = selected.map(|choice| &choice.action) {
        let available = message.is_some_and(|message| !message.from_me && !message.edited)
            && app.chat(chat).is_some_and(|chat| chat.can_send());
        let pending = app
            .interactive_sending
            .contains(&(chat.to_owned(), id.to_owned()));
        let enabled = available && app.is_connected() && !pending;
        if !enabled {
            rows = rows.push(look::hint(model.tr(if !available {
                "This list can no longer receive replies."
            } else if pending {
                "Sending reply…"
            } else {
                "Connect to WhatsApp to reply"
            })));
        }
        let mut section = "";
        for (choice, option) in options.iter().enumerate() {
            if section != option.section {
                section = &option.section;
                if !section.is_empty() {
                    rows = rows.push(widget::text::heading(section));
                }
            }
            rows = rows.push(
                widget::button::custom(
                    body()
                        .push(widget::text::body(option.title.as_str()))
                        .push_maybe(
                            (!option.description.is_empty())
                                .then(|| look::hint(option.description.as_str())),
                        ),
                )
                .class(look::row_class())
                .width(Length::Fill)
                .on_press_maybe(enabled.then(|| {
                    close_after([Action::ReplyInteractive {
                        chat: chat.to_owned(),
                        message: id.to_owned(),
                        button,
                        choice: Some(choice),
                    }])
                })),
            );
        }
    } else {
        rows = rows.push(look::hint(model.tr("This list is no longer available.")));
    }
    surface(model, title, rows, "Close")
}

pub(super) fn sticker_pack(model: &Model) -> Element<'_> {
    let app = &model.app;
    let mut rows = body();
    if let Some((pack, publisher)) = &app.sticker_preview {
        rows = rows
            .push(widget::text::heading(pack.name.as_str()))
            .push(look::hint(publisher.as_str()));
        for stickers in pack.stickers.chunks(4) {
            rows = rows.push(
                widget::row::with_children(
                    stickers
                        .iter()
                        .map(|path| {
                            widget::image(widget::image::Handle::from_path(path))
                                .width(56)
                                .height(56)
                                .into()
                        })
                        .collect::<Vec<_>>(),
                )
                .spacing(cosmic::theme::spacing().space_xs),
            );
        }
        rows = rows.push(button(model, "Add to my stickers", Action::AddStickerPack));
    } else if app.sticker_preview_pending {
        rows = rows.push(super::super::login::busy(model.tr("Downloading the pack…")));
    }
    surface(model, model.tr("Sticker pack"), rows, "Close")
}

pub(super) fn sticker_maker(model: &Model) -> Element<'_> {
    let mut rows = body();
    if let Some(draft) = &model.app.sticker_draft {
        rows = rows.push(super::crop::view(draft));
        let largest = draft.width.min(draft.height).max(1);
        let smallest = (largest / 8).max(1);
        rows = rows
            .push(widget::text::body(model.tr("Size")))
            .push(widget::slider(
                smallest as f32..=largest as f32,
                draft.crop.side as f32,
                |side| {
                    edit("sticker crop size", move |model| {
                        if let Some(draft) = &mut model.app.sticker_draft {
                            draft.crop =
                                draft
                                    .crop
                                    .resized(side.round() as u32, draft.width, draft.height);
                        }
                    })
                },
            ));
        if draft.transparent {
            rows = rows.push(
                widget::toggler(draft.keep_transparent)
                    .label(model.tr("Keep the transparent background"))
                    .width(Length::Fill)
                    .on_toggle(|value| {
                        edit("sticker transparency", move |model| {
                            if let Some(draft) = &mut model.app.sticker_draft {
                                draft.keep_transparent = value;
                            }
                        })
                    }),
            );
        }
        rows = rows
            .push(
                widget::text_input(
                    model.tr("Emojis that describe it, like \u{1f602} or \u{2764}\u{fe0f}"),
                    draft.emojis.as_str(),
                )
                .on_input(|value| {
                    edit("sticker description", move |model| {
                        if let Some(draft) = &mut model.app.sticker_draft {
                            draft.emojis.clone_from(&value);
                        }
                    })
                }),
            )
            .push(button(
                model,
                "Add to favorites",
                Action::MakeSticker { send: false },
            ));
        if model.app.open_chat.is_some() {
            rows = rows.push(button(model, "Send", Action::MakeSticker { send: true }));
        }
    }
    surface(model, model.tr("Make a sticker"), rows, "Cancel")
}

pub(super) fn message_info<'a>(model: &'a Model, chat: &str, id: &str) -> Element<'a> {
    let app = &model.app;
    let Some(message) = app.conversations.get(chat).and_then(|c| c.message(id)) else {
        return surface(
            model,
            model.tr("Message info"),
            body().push(look::hint(model.tr("This message is no longer available."))),
            "Close",
        );
    };
    let kind = ChatKind::from_id(chat);
    let delivery = cosmiczap_core::ui::conversation::display_delivery(
        message.status,
        message.from_me,
        kind,
        app.account_receipts_off,
    );
    let mut rows = body().push(
        widget::container(
            body()
                .push(widget::text::body(message.content.summary_in(app.locale)))
                .push(look::hint(cosmiczap_core::util::clock(message.timestamp))),
        )
        .class(look::bubble(message.from_me, false))
        .padding(cosmic::theme::spacing().space_xs),
    );
    if kind != ChatKind::Group {
        let read = matches!(delivery, Delivery::Read | Delivery::Played);
        for (title, reached, at) in [
            (
                if delivery == Delivery::Played {
                    "Played"
                } else {
                    "Read"
                },
                read,
                message.read_at,
            ),
            (
                "Delivered",
                read || delivery == Delivery::Delivered,
                message.delivered_at,
            ),
        ] {
            let when = if reached {
                at.filter(|&at| at > 0)
                    .map(|at| cosmiczap_core::util::moment_stamp(app.locale, at))
                    .unwrap_or_else(|| model.tr("Time not recorded"))
            } else {
                "—".into()
            };
            rows = rows
                .push(widget::text::heading(model.tr(title)))
                .push(look::hint(when));
        }
    } else if let Some(receipts) = app
        .message_receipts
        .as_ref()
        .filter(|receipts| receipts.chat == chat && receipts.message == id)
    {
        if receipts.recipients.is_empty() {
            rows = rows.push(look::hint(model.tr("No receipts were recorded for this message. Details are available for messages sent from now on.")));
        } else {
            if !receipts.audience_known() {
                rows = rows.push(look::hint(model.tr("Some receipts for this message were not recorded. Details are complete for messages sent from now on.")));
            }
            let played = receipts.played();
            if !played.is_empty() {
                rows = section(model, rows, "Played by", played, |r| r.played_at);
            }
            rows = section(model, rows, "Read by", receipts.read(), |r| r.read_at);
            rows = section(model, rows, "Delivered to", receipts.delivered(), |r| {
                r.delivered_at
            });
            let remaining = receipts.remaining();
            if remaining > 0 {
                rows = rows.push(look::hint(
                    cosmiczap_core::i18n::ngettext(
                        app.locale,
                        "{} remaining",
                        "{} remaining",
                        remaining as u32,
                    )
                    .replace("{}", &remaining.to_string()),
                ));
            }
        }
    } else {
        rows = rows.push(super::super::login::busy(model.tr("Loading…")));
    }
    surface(model, model.tr("Message info"), rows, "Close")
}

fn section<'a>(
    model: &'a Model,
    mut rows: Body<'a>,
    title: &'static str,
    recipients: Vec<&Recipient>,
    timestamp: impl Fn(&Recipient) -> Option<i64>,
) -> Body<'a> {
    rows = rows.push(widget::text::heading(model.tr(title)));
    if recipients.is_empty() {
        rows = rows.push(look::hint(model.tr("No one yet")));
    }
    for recipient in recipients {
        rows = rows.push(identity(
            model,
            &recipient.id,
            model.app.display_name(&recipient.id),
            timestamp(recipient),
        ));
    }
    rows
}

fn identity<'a>(model: &'a Model, id: &str, name: String, at: Option<i64>) -> Element<'a> {
    let detail = at
        .filter(|&at| at > 0)
        .map(|at| look::hint(cosmiczap_core::util::moment_stamp(model.app.locale, at)));
    widget::row::with_children(vec![
        look::avatar(model.avatar(id), &name, 34.0),
        widget::column::with_capacity(2)
            .push(widget::text::body(name))
            .push_maybe(detail)
            .into(),
    ])
    .spacing(cosmic::theme::spacing().space_xs)
    .align_y(Alignment::Center)
    .into()
}
