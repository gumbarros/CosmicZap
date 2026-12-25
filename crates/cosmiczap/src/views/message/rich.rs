//! Render the core's parsed WhatsApp spans with native text shaping.

use cosmic::iced::{Color, Font, font, widget::rich_text, widget::span};
use cosmiczap_core::{
    markup,
    model::{Action, MentionRef},
};

use super::{Element, Event, Model};
use crate::{menu, model::toggle};

#[derive(Clone)]
enum Link {
    Open(Action),
    Phone(String),
}

fn phone_key(model: &Model, phone: &str) -> String {
    format!("message-phone:{}:{phone}", model.app.account().id)
}

/// Renders formatting and resolves the same links as the chat.
pub fn text<'a>(model: &'a Model, text: &str, mentions: &[MentionRef]) -> Element<'a> {
    let names: Vec<_> = mentions
        .iter()
        .map(|mention| markup::Mention {
            user: mention.user.clone(),
            name: model.app.mention_name(&mention.id),
        })
        .collect();
    let large = cosmiczap_core::emoji::only_emoji(text).is_some_and(|count| count <= 3);
    let accent: Color = cosmic::theme::active().cosmic().accent_color().into();
    let mut phone_menu = None;
    let spans: Vec<_> = markup::parse(text, &names)
        .into_iter()
        .map(|run| {
            let mut face = if run.mono {
                Font::MONOSPACE
            } else {
                Font::DEFAULT
            };
            if run.bold || run.mention.is_some() {
                face.weight = font::Weight::Bold;
            }
            if run.italic {
                face.style = font::Style::Italic;
            }
            let mention = run.mention.as_ref().and_then(|user| {
                mentions.iter().find(|mention| {
                    &mention.user == user
                        && mention.id.split_once('@').is_some_and(|(number, server)| {
                            matches!(server, "s.whatsapp.net" | "lid")
                                && !number.is_empty()
                                && number.bytes().all(|byte| byte.is_ascii_digit())
                        })
                })
            });
            let link = run
                .link
                .map(|url| {
                    if let Some(phone) = url.strip_prefix("tel:") {
                        let key = phone_key(model, phone);
                        if model.is_open(&key) {
                            phone_menu = Some((key.clone(), phone.to_owned(), run.text.clone()));
                        }
                        Link::Phone(key)
                    } else {
                        Link::Open(Action::OpenUrl(url))
                    }
                })
                .or_else(|| {
                    mention.map(|mention| Link::Open(Action::OpenInfo(mention.id.clone())))
                });
            span(run.text)
                .font(face)
                .strikethrough(run.strike)
                .underline(link.is_some())
                .color_maybe(link.as_ref().map(|_| accent))
                .link_maybe(link)
        })
        .collect();
    let block = rich_text(spans)
        .size(if large { 34 } else { 14 })
        .on_link_click(|link| match link {
            Link::Open(action) => Event::Do(action),
            Link::Phone(key) => toggle(key),
        });
    let Some((key, phone, text)) = phone_menu else {
        return block.into();
    };
    menu::button(model, &key, block, || {
        let choose = |action| Event::Batch(vec![toggle(&key), Event::Do(action)]);
        vec![
            menu::item(
                model.tr("Message"),
                "mail-message-new-symbolic",
                choose(Action::NewContact {
                    phone,
                    first: String::new(),
                    last: String::new(),
                    to_phone: None,
                }),
            ),
            menu::item(
                model.tr("Copy number"),
                "edit-copy-symbolic",
                choose(Action::CopyText(text)),
            ),
        ]
    })
}
