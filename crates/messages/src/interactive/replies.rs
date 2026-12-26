//! Maps known choices to whatsapp-rust message types.

use super::*;

fn present(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.trim().is_empty())
}

pub(super) fn buttons(id: Option<&str>, label: Option<&str>) -> Option<wa::Message> {
    use wa::message::buttons_response_message::{Response, Type};
    Some({
        let mut proto = wa::Message::default();
        proto.buttons_response_message = MessageField::some({
            let mut proto = wa::message::ButtonsResponseMessage::default();
            proto.selected_button_id = Some(present(id)?.into());
            proto.response = Some(Response::SelectedDisplayText(present(label)?.into()));
            proto.r#type = Some(Type::DISPLAY_TEXT);
            proto
        });
        proto
    })
}

pub(super) fn template(
    id: Option<&str>,
    label: Option<&str>,
    index: Option<u32>,
) -> Option<wa::Message> {
    Some({
        let mut proto = wa::Message::default();
        proto.template_button_reply_message = MessageField::some({
            let mut proto = wa::message::TemplateButtonReplyMessage::default();
            proto.selected_id = Some(present(id)?.into());
            proto.selected_display_text = Some(present(label)?.into());
            proto.selected_index = Some(index?);
            proto
        });
        proto
    })
}

fn native_reply(name: &str, id: &str, label: &str) -> wa::Message {
    use wa::message::interactive_response_message::{
        Body, InteractiveResponseMessage, NativeFlowResponseMessage,
    };
    {
        let mut proto = wa::Message::default();
        proto.interactive_response_message = MessageField::some({
            let mut proto = wa::message::InteractiveResponseMessage::default();
            proto.body = MessageField::some({
                let mut proto = Body::default();
                proto.text = Some(label.into());
                proto.format =
                    Some(wa::message::interactive_response_message::body::Format::EXTENSIONS_1);
                proto
            });
            proto.interactive_response_message = Some(
                InteractiveResponseMessage::NativeFlowResponseMessage(Box::new({
                    let mut proto = NativeFlowResponseMessage::default();
                    proto.name = Some(name.into());
                    proto.params_json = Some(serde_json::json!({"id": id}).to_string());
                    proto.version = Some(1);
                    proto
                })),
            );
            proto
        });
        proto
    }
}

pub(super) fn native(
    name: Option<&str>,
    label: Option<&str>,
    value: &serde_json::Value,
) -> (InteractiveAction, Vec<wa::Message>) {
    let field = |key| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .and_then(|v| present(Some(v)))
    };
    match name {
        Some("quick_reply") if present(label).is_some() && field("id").is_some() => (
            InteractiveAction::Reply,
            vec![native_reply(
                "quick_reply",
                field("id").unwrap(),
                label.unwrap(),
            )],
        ),
        Some("cta_copy") if field("copy_code").is_some() => (
            InteractiveAction::Copy(field("copy_code").unwrap().into()),
            Vec::new(),
        ),
        Some("single_select") => {
            let mut options = Vec::new();
            let mut replies = Vec::new();
            if let Some(sections) = value.get("sections").and_then(|v| v.as_array()) {
                for section in sections {
                    let Some(rows) = section.get("rows").and_then(|v| v.as_array()) else {
                        continue;
                    };
                    for row in rows {
                        let title = row.get("title").and_then(|v| v.as_str());
                        let id = row.get("id").and_then(|v| v.as_str());
                        let (Some(title), Some(id)) = (present(title), present(id)) else {
                            continue;
                        };
                        options.push(InteractiveOption {
                            section: section
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .into(),
                            title: title.into(),
                            description: row
                                .get("description")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .into(),
                        });
                        replies.push(native_reply("single_select", id, title));
                    }
                }
            }
            if options.is_empty() {
                (InteractiveAction::Unavailable, Vec::new())
            } else {
                (InteractiveAction::Select(options), replies)
            }
        }
        _ => (InteractiveAction::Unavailable, Vec::new()),
    }
}

pub(super) fn list(
    message: &wa::message::ListMessage,
) -> (Vec<InteractiveOption>, Vec<wa::Message>) {
    use wa::message::{list_message, list_response_message};
    if message.list_type != Some(list_message::ListType::SINGLE_SELECT) {
        return (Vec::new(), Vec::new());
    }
    let mut options = Vec::new();
    let mut replies = Vec::new();
    for section in &message.sections {
        for row in &section.rows {
            let (Some(title), Some(id)) = (
                present(row.title.as_deref()),
                present(row.row_id.as_deref()),
            ) else {
                continue;
            };
            options.push(InteractiveOption {
                section: section.title.clone().unwrap_or_default(),
                title: title.into(),
                description: row.description.clone().unwrap_or_default(),
            });
            replies.push({
                let mut proto = wa::Message::default();
                proto.list_response_message = MessageField::some({
                    let mut proto = wa::message::ListResponseMessage::default();
                    proto.title = Some(title.into());
                    proto.description = row.description.clone();
                    proto.list_type = Some(list_response_message::ListType::SINGLE_SELECT);
                    proto.single_select_reply = MessageField::some({
                        let mut proto = list_response_message::SingleSelectReply::default();
                        proto.selected_row_id = Some(id.into());
                        proto
                    });
                    proto
                });
                proto
            });
        }
    }
    (options, replies)
}

/// Re-resolve every click against the archived protobuf, never UI-supplied ids or text.
pub fn response(
    original: &wa::Message,
    button: usize,
    choice: Option<usize>,
) -> Option<wa::Message> {
    let base = original.base_message();
    let parsed = parse(base)?;
    let Content::Interactive {
        card: Some(card), ..
    } = classify(base)?
    else {
        return None;
    };
    let index = match (&card.buttons.get(button)?.action, choice) {
        (InteractiveAction::Reply, None) => 0,
        (InteractiveAction::Select(options), Some(index)) if index < options.len() => index,
        _ => return None,
    };
    parsed.replies.get(button)?.get(index).cloned()
}
