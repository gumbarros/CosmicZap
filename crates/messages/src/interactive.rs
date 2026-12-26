//! Presentation of interactive payloads decoded by whatsapp-rust.
//! Never expose flow JSON, internal ids, or template substitution parameters.

use super::*;

mod replies;
pub use replies::response;

#[derive(Default)]
pub(crate) struct Text {
    parts: Vec<String>,
    body: Vec<String>,
    buttons: Vec<InteractiveButton>,
    /// Kept beside display rows while parsing, never serialized into the model.
    replies: Vec<Vec<wa::Message>>,
    omitted: bool,
}

impl Text {
    fn push(&mut self, value: Option<&str>) {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            self.parts.push(value.to_owned());
            self.body.push(value.to_owned());
        }
    }

    fn action(
        &mut self,
        value: Option<&str>,
        url: Option<&str>,
        action: InteractiveAction,
        replies: Vec<wa::Message>,
    ) {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            self.parts.push(format!("• {value}"));
            self.buttons.push(InteractiveButton {
                label: value.to_owned(),
                url: url.and_then(web_url),
                action,
            });
            self.replies.push(replies);
        } else {
            self.omitted = true;
        }
    }

    fn native_button(&mut self, name: Option<&str>, json: Option<&str>) {
        // Only recognized actions are executable. Never echo arbitrary JSON
        // back to the sender or expose private flow fields to the interface.
        let Some(json) = json.filter(|json| json.len() <= 64 * 1024) else {
            self.omitted = true;
            return;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
            self.omitted = true;
            return;
        };
        let label = value
            .get("display_text")
            .and_then(|v| v.as_str())
            .or_else(|| value.get("title").and_then(|v| v.as_str()));
        let (action, replies) = replies::native(name, label, &value);
        self.action(
            label,
            (name == Some("cta_url"))
                .then(|| value.get("url").and_then(|v| v.as_str()))
                .flatten(),
            action,
            replies,
        );
    }

    fn interactive(&mut self, message: &wa::message::InteractiveMessage, depth: usize) {
        use wa::message::interactive_message::InteractiveMessage as Payload;
        // Malformed nested carousels should not grow the call stack indefinitely.
        if depth >= 8 {
            return;
        }
        if let Some(header) = message.header.as_option() {
            self.push(header.title.as_deref());
            self.push(header.subtitle.as_deref());
        }
        self.push(
            message
                .body
                .as_option()
                .and_then(|body| body.text.as_deref()),
        );
        self.push(
            message
                .footer
                .as_option()
                .and_then(|footer| footer.text.as_deref()),
        );
        match message.interactive_message.as_ref() {
            Some(Payload::NativeFlowMessage(flow)) => {
                for button in &flow.buttons {
                    self.native_button(
                        button.name.as_deref(),
                        button.button_params_json.as_deref(),
                    );
                }
            }
            Some(Payload::CarouselMessage(carousel)) => {
                for card in &carousel.cards {
                    self.interactive(card, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn hydrated(&mut self, template: &wa::message::template_message::HydratedFourRowTemplate) {
        use wa::hydrated_template_button::HydratedButton;
        use wa::message::template_message::hydrated_four_row_template::Title;
        if let Some(Title::HydratedTitleText(title)) = &template.title {
            self.push(Some(title));
        }
        self.push(template.hydrated_content_text.as_deref());
        self.push(template.hydrated_footer_text.as_deref());
        for button in &template.hydrated_buttons {
            let label = match &button.hydrated_button {
                Some(HydratedButton::QuickReplyButton(button)) => button.display_text.as_deref(),
                Some(HydratedButton::UrlButton(button)) => button.display_text.as_deref(),
                Some(HydratedButton::CallButton(button)) => button.display_text.as_deref(),
                _ => None,
            };
            let url = match &button.hydrated_button {
                Some(HydratedButton::UrlButton(button)) => button.url.as_deref(),
                _ => None,
            };
            let reply = match &button.hydrated_button {
                Some(HydratedButton::QuickReplyButton(reply)) => {
                    replies::template(reply.id.as_deref(), label, button.index)
                }
                _ => None,
            };
            self.reply_button(label, url, reply);
        }
    }

    fn reply_button(&mut self, label: Option<&str>, url: Option<&str>, reply: Option<wa::Message>) {
        let action = if reply.is_some() {
            InteractiveAction::Reply
        } else {
            InteractiveAction::Unavailable
        };
        self.action(label, url, action, reply.into_iter().collect());
    }

    fn finish(self, base: &wa::Message, is_request: bool) -> Content {
        let image = image(base).map(|image| {
            super::media(
                image.mimetype.as_ref(),
                image.file_length,
                image.width,
                image.height,
            )
        });
        let attachment = document(base).map(super::document_attachment);
        let children = carousel_messages(base);
        let carousel = children.is_some();
        let needs_phone = self.omitted
            || (!carousel && self.body.is_empty() && image.is_none() && attachment.is_none())
            || has_unrendered_content(base);
        let card = is_request.then(|| {
            let body = if let Some(parent) = envelope(base).filter(|_| carousel) {
                let mut parent = parent.clone();
                parent.interactive_message = None;
                let mut text = Text::default();
                text.interactive(&parent, 0);
                text.body.join("\n\n")
            } else {
                self.body.join("\n\n")
            };
            Box::new(InteractiveCard {
                body,
                buttons: if carousel { Vec::new() } else { self.buttons },
                image,
                document: attachment,
                needs_phone,
                carousel: children
                    .unwrap_or_default()
                    .iter()
                    .map(|child| {
                        let mut text = Text::default();
                        text.interactive(child, 1);
                        let base = {
                            let mut proto = wa::Message::default();
                            proto.interactive_message = super::MessageField::some(child.clone());
                            proto
                        };
                        let picture = image_at(&base, None);
                        // Local actions need no carousel reply envelope. Keep other
                        // actions disabled until the library supports that envelope.
                        for button in &mut text.buttons {
                            if matches!(
                                button.action,
                                InteractiveAction::Reply | InteractiveAction::Select(_)
                            ) {
                                button.action = InteractiveAction::Unavailable;
                            }
                        }
                        InteractiveCard {
                            body: text.body.join("\n\n"),
                            buttons: text.buttons,
                            image: picture.map(|m| {
                                super::media(m.mimetype.as_ref(), m.file_length, m.width, m.height)
                            }),
                            thumbnail: picture.and_then(|m| m.jpeg_thumbnail.clone()),
                            needs_phone: text.omitted
                                || has_unrendered_content(&base)
                                // shortcut: carousel documents stay phone-only, revisit when cards support files.
                                || document(&base).is_some()
                                || carousel_messages(&base).is_some(),
                            ..Default::default()
                        }
                    })
                    .collect(),
                thumbnail: None,
            })
        });
        Content::Interactive {
            text: if self.parts.is_empty() {
                card.as_ref()
                    .and_then(|card| card.document.as_ref())
                    .map_or_else(
                        || "Interactive message".into(),
                        |document| format!("Document: {}", document.file_name),
                    )
            } else {
                self.parts.join("\n\n")
            },
            card,
        }
    }
}

pub fn classify(base: &wa::Message) -> Option<Content> {
    let text = parse(base)?;
    Some(text.finish(base, is_request(base)))
}

pub fn is_request(base: &wa::Message) -> bool {
    base.interactive_message.is_set()
        || base.buttons_message.is_set()
        || base.list_message.is_set()
        || base.template_message.is_set()
}

pub(crate) fn parse(base: &wa::Message) -> Option<Text> {
    let mut text = Text::default();
    if let Some(message) = base.interactive_message.as_option() {
        text.interactive(message, 0);
    } else if let Some(message) = base.buttons_message.as_option() {
        if let Some(wa::message::buttons_message::Header::Text(title)) = &message.header {
            text.push(Some(title));
        }
        text.push(message.content_text.as_deref());
        text.push(message.footer_text.as_deref());
        for button in &message.buttons {
            let label = button
                .button_text
                .as_option()
                .and_then(|label| label.display_text.as_deref());
            if let Some(flow) = button.native_flow_info.as_option()
                && button.r#type == Some(wa::message::buttons_message::button::Type::NATIVE_FLOW)
            {
                text.native_button(flow.name.as_deref(), flow.params_json.as_deref());
            } else if label.is_some_and(|label| !label.trim().is_empty()) {
                let reply = (button.r#type
                    == Some(wa::message::buttons_message::button::Type::RESPONSE))
                .then(|| replies::buttons(button.button_id.as_deref(), label))
                .flatten();
                text.reply_button(label, None, reply);
            } else if let Some(flow) = button.native_flow_info.as_option() {
                text.native_button(flow.name.as_deref(), flow.params_json.as_deref());
            } else {
                text.omitted = true;
            }
        }
    } else if let Some(message) = base.list_message.as_option() {
        text.push(message.title.as_deref());
        text.push(message.description.as_deref());
        text.push(message.footer_text.as_deref());
        if message.button_text.is_some() {
            let (options, replies) = replies::list(message);
            let action = if options.is_empty() {
                InteractiveAction::Unavailable
            } else {
                InteractiveAction::Select(options)
            };
            text.action(message.button_text.as_deref(), None, action, replies);
        }
        for section in &message.sections {
            if let Some(title) = &section.title {
                text.parts.push(title.clone());
            }
            for row in &section.rows {
                let label = row
                    .title
                    .as_deref()
                    .filter(|title| !title.trim().is_empty())
                    .map(|title| format!("• {title}"));
                if let Some(label) = label {
                    text.parts.push(label);
                }
                if let Some(description) = &row.description {
                    text.parts.push(description.clone());
                }
            }
        }
    } else if let Some(message) = base.template_message.as_option() {
        use wa::message::template_message::Format;
        if let Some(template) = message.hydrated_template.as_option() {
            text.hydrated(template);
        } else {
            match &message.format {
                Some(Format::HydratedFourRowTemplate(template)) => text.hydrated(template),
                Some(Format::InteractiveMessageTemplate(template)) => text.interactive(template, 0),
                // Non-hydrated templates contain references and substitution
                // parameters, not the rendered message. Do not invent text.
                _ => {}
            }
        }
    } else if let Some(message) = base.buttons_response_message.as_option() {
        if let Some(wa::message::buttons_response_message::Response::SelectedDisplayText(label)) =
            &message.response
        {
            text.push(Some(label));
        }
    } else if let Some(message) = base.list_response_message.as_option() {
        text.push(message.title.as_deref());
        text.push(message.description.as_deref());
    } else if let Some(message) = base.interactive_response_message.as_option() {
        text.push(
            message
                .body
                .as_option()
                .and_then(|body| body.text.as_deref()),
        );
    } else {
        let message = base.template_button_reply_message.as_option()?;
        text.push(message.selected_display_text.as_deref());
    }
    Some(text)
}

/// Keep URL actions within the same schemes as ordinary web links.
pub(crate) fn web_url(value: &str) -> Option<String> {
    let url = reqwest::Url::parse(value).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

pub fn hydrated(
    base: &wa::Message,
) -> Option<&wa::message::template_message::HydratedFourRowTemplate> {
    let message = base.template_message.as_option()?;
    message
        .hydrated_template
        .as_option()
        .or_else(|| match &message.format {
            Some(wa::message::template_message::Format::HydratedFourRowTemplate(template)) => {
                Some(template.as_ref())
            }
            _ => None,
        })
}

pub fn envelope(base: &wa::Message) -> Option<&wa::message::InteractiveMessage> {
    base.interactive_message.as_option().or_else(|| {
        match &base.template_message.as_option()?.format {
            Some(wa::message::template_message::Format::InteractiveMessageTemplate(message)) => {
                Some(message.as_ref())
            }
            _ => None,
        }
    })
}

/// The library's normal image downloader also handles images inside templates.
/// Do not select an arbitrary carousel card: each card has a separate attachment.
pub fn image(base: &wa::Message) -> Option<&wa::message::ImageMessage> {
    use wa::message::{
        buttons_message::Header, interactive_message::header::Media,
        template_message::hydrated_four_row_template::Title,
    };
    if let Some(message) = envelope(base)
        && let Some(header) = message.header.as_option()
        && let Some(Media::ImageMessage(image)) = &header.media
    {
        return Some(image);
    }
    if let Some(message) = base.buttons_message.as_option()
        && let Some(Header::ImageMessage(image)) = &message.header
    {
        return Some(image);
    }
    if let Some(template) = hydrated(base)
        && let Some(Title::ImageMessage(image)) = &template.title
    {
        return Some(image);
    }
    None
}

/// The message's own document header, not an arbitrary carousel card.
pub fn document(base: &wa::Message) -> Option<&wa::message::DocumentMessage> {
    use wa::message::{
        buttons_message::Header, interactive_message::header::Media,
        template_message::hydrated_four_row_template::Title,
    };
    // Mixed templates must use the same attachment for display, download and export.
    if image(base).is_some() || carousel_messages(base).is_some() {
        return None;
    }
    if let Some(message) = envelope(base)
        && let Some(header) = message.header.as_option()
        && let Some(Media::DocumentMessage(document)) = &header.media
    {
        return Some(document);
    }
    if let Some(message) = base.buttons_message.as_option()
        && let Some(Header::DocumentMessage(document)) = &message.header
    {
        return Some(document);
    }
    if let Some(template) = hydrated(base)
        && let Some(Title::DocumentMessage(document)) = &template.title
    {
        return Some(document);
    }
    None
}

pub(crate) fn carousel_messages(base: &wa::Message) -> Option<&[wa::message::InteractiveMessage]> {
    if let Some(wa::message::interactive_message::InteractiveMessage::CarouselMessage(carousel)) =
        &envelope(base)?.interactive_message
    {
        Some(&carousel.cards)
    } else {
        None
    }
}

pub fn image_at(base: &wa::Message, card: Option<usize>) -> Option<&wa::message::ImageMessage> {
    match card {
        None => image(base),
        Some(index) => {
            let child = carousel_messages(base)?.get(index)?;
            if let Some(wa::message::interactive_message::header::Media::ImageMessage(image)) =
                &child.header.as_option()?.media
            {
                Some(image)
            } else {
                None
            }
        }
    }
}

/// Gives the normal downloader a top-level attachment, without changing its keys.
pub fn download_base(base: &wa::Message, card: Option<usize>) -> Option<wa::Message> {
    if let Some(image) = image_at(base, card) {
        let mut proto = wa::Message::default();
        proto.image_message = MessageField::some(image.clone());
        Some(proto)
    } else if card.is_some() {
        None
    } else if let Some(document) = document(base) {
        let mut proto = wa::Message::default();
        proto.document_message = MessageField::some(document.clone());
        Some(proto)
    } else {
        Some(base.clone())
    }
}

pub(crate) fn has_unrendered_content(base: &wa::Message) -> bool {
    use wa::message::interactive_message::InteractiveMessage as Payload;
    let attachment = image(base).is_some() || document(base).is_some();
    if !attachment && hydrated(base).and_then(|template| template.title.as_ref()).is_some_and(|title| {
        !matches!(title, wa::message::template_message::hydrated_four_row_template::Title::HydratedTitleText(_))
    }) {
        return true;
    }
    if let Some(message) = envelope(base) {
        return message.header.as_option().is_some_and(|h| {
            ((h.media.is_some() || h.has_media_attachment == Some(true)) && !attachment)
                || h.bloks_widget.is_set()
        }) || message
            .footer
            .as_option()
            .is_some_and(|f| f.media.is_some())
            || message.bloks_widget.is_set()
            || matches!(
                message.interactive_message,
                Some(Payload::ShopStorefrontMessage(_) | Payload::CollectionMessage(_))
            );
    }
    base.buttons_message.as_option().is_some_and(|m| {
        m.header
            .as_ref()
            .is_some_and(|header| !matches!(header, wa::message::buttons_message::Header::Text(_)))
            && !attachment
    })
}

pub fn context(base: &wa::Message) -> Option<&wa::ContextInfo> {
    base.interactive_message
        .as_option()
        .and_then(|m| m.context_info.as_option())
        .or_else(|| {
            base.buttons_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            base.list_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            base.template_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            base.buttons_response_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            base.list_response_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            base.interactive_response_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
        .or_else(|| {
            base.template_button_reply_message
                .as_option()
                .and_then(|m| m.context_info.as_option())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readable(message: &wa::Message) -> String {
        let wire = message.encode_to_vec();
        let decoded = wa::Message::decode_from_slice(&wire).unwrap();
        match super::super::classify(decoded.base_message()) {
            Some(Content::Interactive { text, .. }) => text,
            other => panic!("unexpected classification: {other:?}"),
        }
    }

    fn buttons() -> wa::Message {
        use wa::message::buttons_message::{Button, Header, button::ButtonText};
        {
            let mut proto = wa::Message::default();
            proto.buttons_message = MessageField::some({
                let mut proto = wa::message::ButtonsMessage::default();
                proto.header = Some(Header::Text("Order ready 📦".into()));
                proto.content_text = Some("Collect *today*".into());
                proto.footer_text = Some("Thank you".into());
                proto.buttons = vec![{
                    let mut proto = Button::default();
                    proto.button_id = Some("hidden-button-id".into());
                    proto.button_text = MessageField::some({
                        let mut proto = ButtonText::default();
                        proto.display_text = Some("View order".into());
                        proto
                    });
                    proto
                }];
                proto.context_info = MessageField::some({
                    let mut proto = wa::ContextInfo::default();
                    proto.mentioned_jid = vec!["4917663430455@s.whatsapp.net".into()];
                    proto.is_forwarded = Some(true);
                    proto
                });
                proto
            });
            proto
        }
    }

    #[test]
    fn missing_or_unrenderable_text_has_a_phone_fallback() {
        let message = {
            let mut proto = wa::Message::default();
            proto.template_message = MessageField::some({
                let mut proto = wa::message::TemplateMessage::default();
                proto.template_id = Some("hidden-template-id".into());
                proto
            });
            proto
        };
        assert_eq!(readable(&message), "Interactive message");
        let mut text = Text::default();
        for json in [
            "{broken",
            r#"{"id":"hidden","token":"secret"}"#,
            r#"{"display_text":42}"#,
        ] {
            text.native_button(None, Some(json));
        }
        assert_eq!(
            text.finish(&wa::Message::default(), false),
            Content::Interactive {
                text: "Interactive message".into(),
                card: None
            }
        );
        assert_eq!(classify(&wa::Message::default()), None);
    }

    #[test]
    fn button_labels_are_separate_from_the_body_and_urls_are_checked() {
        let Some(Content::Interactive {
            text,
            card: Some(card),
        }) = classify(&buttons())
        else {
            panic!("card")
        };
        assert!(text.contains("• View order"));
        assert!(!card.body.contains("View order"));
        assert_eq!(card.buttons[0].label, "View order");
        assert_eq!(card.buttons[0].url, None);
        let mut text = Text::default();
        for (name, params) in [
            (
                "cta_url",
                r#"{"display_text":"Website","url":"https://example.com/"}"#,
            ),
            (
                "quick_reply",
                r#"{"display_text":"Reply","url":"https://example.com/"}"#,
            ),
            (
                "cta_url",
                r#"{"display_text":"Bad link","url":"javascript:alert(1)"}"#,
            ),
            (
                "cta_url",
                r#"{"display_text":"Local file","url":"file:///tmp/example"}"#,
            ),
        ] {
            text.native_button(Some(name), Some(params));
        }
        assert_eq!(text.buttons[0].url.as_deref(), Some("https://example.com/"));
        assert!(text.buttons[1..].iter().all(|button| button.url.is_none()));
        assert!(web_url("https://name:password@example.com").is_none());
    }
}
