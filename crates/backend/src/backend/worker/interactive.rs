//! Presentation of interactive payloads decoded by whatsapp-rust.
//! Never expose flow JSON, internal ids, or template substitution parameters.

use super::{BaseMessage, Content, MessageExt, Worker, forwarded_of, recorded_mention_ids, wa};
use crate::messages::interactive::*;
use whatsapp_rust::waproto::protobuf::Message as _;

mod replies;

impl Worker {
    pub(super) fn backfill_interactive(&mut self) {
        const KEY: &str = "interactive_text";
        const VERSION: &str = "5";
        if self.archive.meta(KEY).ok().flatten().as_deref() == Some(VERSION) {
            return;
        }
        let result = (|| -> anyhow::Result<usize> {
            let mut updated = 0;
            for (chat, id, raw) in self.archive.interactive_placeholders()? {
                let Ok(message) = wa::Message::decode_from_slice(&raw) else {
                    continue;
                };
                let base = message.base_message();
                let Some(mut content) = classify(base) else {
                    continue;
                };
                if let Some(old) = self.archive.message(&chat, &id)? {
                    content.keep_local_paths(&old.content);
                }
                self.archive.set_derived(
                    &chat,
                    &id,
                    &content,
                    &self.mentions_of(&recorded_mention_ids(base)),
                    super::thumbnail_of(base).as_deref(),
                    forwarded_of(base),
                )?;
                updated += 1;
            }
            self.archive.set_meta(KEY, VERSION)?;
            Ok(updated)
        })();
        match result {
            Ok(updated) if updated > 0 => {
                log::info!("recovered text for {updated} interactive messages");
                self.emit_chats();
            }
            Err(_) => log::warn!("could not recover interactive text; will retry at next startup"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        MessageField,
        receipt_tests::{PEER, own_message, worker},
    };
    use super::*;
    use crate::model::{InteractiveAction, InteractiveCard};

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
                    proto.mentioned_jid = vec![PEER.into()];
                    proto.is_forwarded = Some(true);
                    proto
                });
                proto
            });
            proto
        }
    }

    fn document_fixture() -> wa::message::DocumentMessage {
        let mut document = wa::message::DocumentMessage::default();
        document.file_name = Some("Invoice\u{202e}.pdf".into());
        document.title = Some("Other title".into());
        document.mimetype = Some("application/pdf".into());
        document.file_length = Some(1234);
        document.page_count = Some(3);
        document.media_key = Some(vec![7; 32]);
        document.direct_path = Some("/synthetic/document".into());
        document.jpeg_thumbnail = Some(vec![1, 2, 3]);
        document
    }

    fn document_headers(document: &wa::message::DocumentMessage) -> Vec<wa::Message> {
        use wa::message::{
            interactive_message::{
                Body, Header, InteractiveMessage as Payload, NativeFlowMessage, header::Media,
                native_flow_message::NativeFlowButton,
            },
            template_message::{
                Format, HydratedFourRowTemplate, hydrated_four_row_template::Title,
            },
        };
        let native = {
            let mut proto = wa::message::InteractiveMessage::default();
            proto.header = MessageField::some({
                let mut proto = Header::default();
                proto.media = Some(Media::DocumentMessage(Box::new(document.clone())));
                proto
            });
            proto.body = MessageField::some({
                let mut proto = Body::default();
                proto.text = Some("Body".into());
                proto
            });
            proto.interactive_message = Some(Payload::NativeFlowMessage(Box::new({
                let mut proto = NativeFlowMessage::default();
                proto.buttons = vec![{
                    let mut proto = NativeFlowButton::default();
                    proto.name = Some("quick_reply".into());
                    proto.button_params_json =
                        Some(r#"{"display_text":"Reply","id":"hidden"}"#.into());
                    proto
                }];
                proto
            })));
            proto
        };
        let mut interactive = wa::Message::default();
        interactive.interactive_message = MessageField::some(native.clone());
        let mut interactive_template = wa::Message::default();
        interactive_template.template_message = MessageField::some({
            let mut proto = wa::message::TemplateMessage::default();
            proto.format = Some(Format::InteractiveMessageTemplate(Box::new(native)));
            proto
        });
        let mut legacy = buttons();
        legacy.buttons_message.as_option_mut().unwrap().header = Some(
            wa::message::buttons_message::Header::DocumentMessage(Box::new(document.clone())),
        );
        let mut template = HydratedFourRowTemplate::default();
        template.title = Some(Title::DocumentMessage(Box::new(document.clone())));
        template.hydrated_content_text = Some("Body".into());
        template.hydrated_buttons = vec![{
            let mut proto = wa::HydratedTemplateButton::default();
            proto.index = Some(7);
            proto.hydrated_button = Some(
                wa::hydrated_template_button::HydratedButton::QuickReplyButton(Box::new({
                    let mut proto =
                        wa::hydrated_template_button::HydratedQuickReplyButton::default();
                    proto.id = Some("hidden".into());
                    proto.display_text = Some("Reply".into());
                    proto
                })),
            );
            proto
        }];
        let mut hydrated = Vec::new();
        for field in [false, true] {
            let mut proto = wa::Message::default();
            proto.template_message = MessageField::some({
                let mut proto = wa::message::TemplateMessage::default();
                if field {
                    proto.hydrated_template = MessageField::some(template.clone());
                } else {
                    proto.format =
                        Some(Format::HydratedFourRowTemplate(Box::new(template.clone())));
                }
                proto
            });
            hydrated.push(proto);
        }
        vec![
            interactive,
            interactive_template,
            legacy,
            hydrated.remove(0),
            hydrated.remove(0),
        ]
    }

    #[test]
    fn interactive_document_headers_reuse_the_standalone_filename_and_download_keys() {
        let mut document = document_fixture();
        for raw in document_headers(&document) {
            let wire = raw.encode_to_vec();
            let decoded = wa::Message::decode_from_slice(&wire).unwrap();
            let base = decoded.base_message();
            assert_eq!(super::document(base), Some(&document));
            assert_eq!(
                download_base(base, None)
                    .unwrap()
                    .document_message
                    .as_option(),
                Some(&document)
            );
            assert!(download_base(base, Some(0)).is_none());
            assert_eq!(super::super::thumbnail_of(base), document.jpeg_thumbnail);
            let Content::Interactive {
                text,
                card: Some(card),
            } = classify(base).unwrap()
            else {
                panic!("card");
            };
            assert!(!text.contains("hidden"));
            assert!(!card.needs_phone);
            assert!(card.image.is_none());
            assert!(!card.buttons.is_empty());
            assert!(!card.body.is_empty());
            let attachment = card.document.unwrap();
            assert_eq!(attachment.file_name, "Invoice_.pdf");
            assert_eq!(attachment.media.mime, "application/pdf");
            assert_eq!(attachment.media.size, 1234);
            assert_eq!(attachment.pages, Some(3));
        }
        let mut standalone = wa::Message::default();
        standalone.document_message = MessageField::some(document.clone());
        let Content::Document {
            file_name, pages, ..
        } = super::super::classify_base(&standalone).unwrap()
        else {
            panic!("document");
        };
        assert_eq!(file_name, "Invoice_.pdf");
        assert_eq!(pages, Some(3));
        document.file_name = Some("Archive.zip".into());
        document.mimetype = Some("application/zip".into());
        let raw = document_headers(&document).remove(0);
        let Content::Interactive {
            card: Some(card), ..
        } = classify(&raw).unwrap()
        else {
            panic!("card");
        };
        let attachment = card.document.unwrap();
        assert_eq!(attachment.file_name, "Archive.zip");
        assert_eq!(attachment.media.mime, "application/zip");
        document.file_name = None;
        document.title = Some("Agenda.pdf".into());
        document.page_count = Some(0);
        assert_eq!(
            super::super::document_attachment(&document).file_name,
            "Agenda.pdf"
        );
        assert_eq!(super::super::document_attachment(&document).pages, None);
        document.title = None;
        assert_eq!(
            super::super::document_attachment(&document).file_name,
            "Document"
        );
    }

    #[test]
    fn mixed_template_uses_only_the_image() {
        use wa::message::{interactive_message::header::Media, template_message::Format};
        let mut headers = document_headers(&document_fixture());
        let mut raw = headers.remove(1);
        let template = raw.template_message.as_option_mut().unwrap();
        template.hydrated_template = headers
            .pop()
            .unwrap()
            .template_message
            .unwrap()
            .hydrated_template;
        let Some(Format::InteractiveMessageTemplate(message)) = &mut template.format else {
            panic!("interactive template");
        };
        message.header.as_option_mut().unwrap().media = Some(Media::ImageMessage(Box::default()));
        let content = classify(&raw).unwrap();
        assert!(content.document_name().is_none());
        assert!(content.media().is_some());
        assert!(download_base(&raw, None).unwrap().image_message.is_set());
    }

    #[test]
    fn interactive_document_translates_only_generated_labels() {
        use crate::i18n::Locale;
        let mut raw = document_headers(&document_fixture()).remove(2);
        let buttons = raw.buttons_message.as_option_mut().unwrap();
        buttons.buttons.clear();
        buttons.footer_text = None;
        buttons.content_text = None;
        let summary = |raw: &wa::Message| classify(raw).unwrap().summary_in(Locale::German);
        assert_eq!(summary(&raw), "Dokument: Invoice_.pdf");
        raw.buttons_message.as_option_mut().unwrap().content_text =
            Some("Document: Invoice_.pdf".into());
        assert_eq!(summary(&raw), "Document: Invoice_.pdf");
    }

    #[test]
    fn interactive_document_backfill_preserves_paths_edits_and_archive_cleanup() {
        let (mut worker, _, _, _) = worker();
        worker.archive.ensure_chat(PEER, "Demo").unwrap();
        let raw = document_headers(&document_fixture()).remove(0);
        let mut message = own_message("document", 123);
        message.content = Content::Unsupported {
            what: "interactive message".into(),
        };
        message.read_at = Some(456);
        message.thumbnail = Some(vec![9]);
        worker
            .archive
            .insert_message(&message, Some(&raw.encode_to_vec()))
            .unwrap();
        worker
            .archive
            .set_reaction(PEER, &message.id, PEER, false, "👍")
            .unwrap();
        worker.archive.set_meta("interactive_text", "4").unwrap();
        worker.backfill_interactive();
        let mut stored = worker.archive.message(PEER, &message.id).unwrap().unwrap();
        let Content::Interactive {
            card: Some(card), ..
        } = &stored.content
        else {
            panic!("card");
        };
        assert_eq!(card.document.as_ref().unwrap().file_name, "Invoice_.pdf");
        assert_eq!(stored.read_at, Some(456));
        assert_eq!(stored.thumbnail, Some(vec![1, 2, 3]));
        assert_eq!(stored.reactions[0].emoji, "👍");
        assert!(stored.content.text_matching("Invoice").is_some());
        assert_eq!(
            worker.archive.search_messages("Invoice", 10).unwrap().len(),
            1
        );
        assert_eq!(
            worker.archive.meta("interactive_text").unwrap().as_deref(),
            Some("5")
        );
        let path = std::path::Path::new("/cache/synthetic/invoice.pdf");
        worker
            .downloads
            .insert((PEER.into(), message.id.clone(), None));
        worker.downloaded(PEER.into(), message.id.clone(), None, Ok(path.to_owned()));
        assert_eq!(
            worker.archive.media_paths().unwrap(),
            [(PEER.into(), message.id.clone(), path.to_owned())]
        );
        assert_eq!(
            worker
                .archive
                .files_only_in(&[PEER.into()], &message.id)
                .unwrap(),
            [path.to_owned()]
        );
        assert!(worker.archive.file_in_use(path).unwrap());
        worker.archive.set_meta("interactive_text", "4").unwrap();
        worker.backfill_interactive();
        stored = worker.archive.message(PEER, &message.id).unwrap().unwrap();
        assert_eq!(stored.content.media().unwrap().path.as_deref(), Some(path));
        assert_eq!(stored.content.place_of_file(path), Some(None));
        assert!(stored.content.media_at_mut(Some(0)).is_none());
        stored.edited = true;
        stored.content = Content::text("Edited");
        worker.archive.insert_message(&stored, None).unwrap();
        worker.archive.set_meta("interactive_text", "4").unwrap();
        worker.backfill_interactive();
        assert_eq!(
            worker
                .archive
                .message(PEER, &message.id)
                .unwrap()
                .unwrap()
                .content,
            Content::text("Edited")
        );
    }

    #[test]
    fn interactive_document_fallback_keeps_unsupported_media_and_carousel_documents() {
        use wa::message::interactive_message::{
            CarouselMessage, Header, InteractiveMessage as Payload, header::Media,
        };
        let fixture = document_fixture();
        let mut header = Header::default();
        header.media = Some(Media::VideoMessage(Box::default()));
        let mut request = wa::message::InteractiveMessage::default();
        request.header = MessageField::some(header);
        let mut raw = wa::Message::default();
        raw.interactive_message = MessageField::some(request.clone());
        let Content::Interactive {
            card: Some(card), ..
        } = classify(&raw).unwrap()
        else {
            panic!("card");
        };
        assert!(card.needs_phone);
        assert!(card.document.is_none());
        assert_eq!(image(&raw), None);
        assert_eq!(document(&raw), None);
        request.header.as_option_mut().unwrap().media =
            Some(Media::DocumentMessage(Box::new(fixture.clone())));
        raw.interactive_message = MessageField::some(request.clone());
        let Content::Interactive {
            card: Some(card), ..
        } = classify(&raw).unwrap()
        else {
            panic!("card");
        };
        assert!(!card.needs_phone);
        assert_eq!(card.document.as_ref().unwrap().file_name, "Invoice_.pdf");
        let Content::Interactive { text, .. } = classify(&raw).unwrap() else {
            panic!("card");
        };
        assert_eq!(text, "Document: Invoice_.pdf");
        let mut carousel = wa::message::InteractiveMessage::default();
        carousel.header = request.header.clone();
        carousel.interactive_message = Some(Payload::CarouselMessage(Box::new({
            let mut proto = CarouselMessage::default();
            proto.cards = vec![request];
            proto
        })));
        raw.interactive_message = MessageField::some(carousel);
        let Content::Interactive {
            card: Some(card), ..
        } = classify(&raw).unwrap()
        else {
            panic!("card");
        };
        assert!(card.needs_phone);
        assert!(card.document.is_none());
        assert!(card.carousel[0].needs_phone);
        assert!(card.carousel[0].document.is_none());
        assert!(download_base(&raw, Some(0)).is_none());

        // A hydrated fallback caption belongs to the sender, even on a carousel.
        raw.interactive_message.as_option_mut().unwrap().header = MessageField::none();
        let mut mixed = document_headers(&fixture).pop().unwrap();
        let template = mixed.template_message.as_option_mut().unwrap();
        let hydrated = template.hydrated_template.as_option_mut().unwrap();
        hydrated.hydrated_buttons.clear();
        hydrated.hydrated_content_text = Some("Document: Invoice_.pdf".into());
        template.format = Some(
            wa::message::template_message::Format::InteractiveMessageTemplate(Box::new(
                raw.interactive_message.unwrap(),
            )),
        );
        let content = classify(&mixed).unwrap();
        assert!(content.document_name().is_none());
        assert!(
            matches!(&content, Content::Interactive { card: Some(card), .. } if card.needs_phone)
        );
        assert_eq!(
            content.summary_in(crate::i18n::Locale::German),
            "Document: Invoice_.pdf"
        );
    }

    #[test]
    fn buttons_keep_display_text_and_context_without_internal_ids() {
        let message = buttons();
        assert_eq!(
            readable(&message),
            "Order ready 📦\n\nCollect *today*\n\nThank you\n\n• View order"
        );
        assert_eq!(super::super::mentioned_of(&message), vec![PEER]);
        assert!(super::super::forwarded_of(&message));
    }

    #[test]
    fn lists_keep_sections_and_descriptions() {
        use wa::message::list_message::{Row, Section};
        let message = {
            let mut proto = wa::Message::default();
            proto.list_message = MessageField::some({
                let mut proto = wa::message::ListMessage::default();
                proto.title = Some("Pickup".into());
                proto.description = Some("Choose a time".into());
                proto.sections = vec![{
                    let mut proto = Section::default();
                    proto.title = Some("Today".into());
                    proto.rows = vec![{
                        let mut proto = Row::default();
                        proto.title = Some("Morning".into());
                        proto.description = Some("09:00 to 12:00".into());
                        proto.row_id = Some("hidden-row-id".into());
                        proto
                    }];
                    proto
                }];
                proto
            });
            proto
        };
        assert_eq!(
            readable(&message),
            "Pickup\n\nChoose a time\n\nToday\n\n• Morning\n\n09:00 to 12:00"
        );
    }

    #[test]
    fn hydrated_templates_support_both_wire_locations_without_duplication() {
        use wa::hydrated_template_button::{HydratedButton, HydratedURLButton};
        use wa::message::template_message::{
            Format, HydratedFourRowTemplate, hydrated_four_row_template::Title,
        };
        let template = {
            let mut proto = HydratedFourRowTemplate::default();
            proto.title = Some(Title::HydratedTitleText("Appointment".into()));
            proto.hydrated_content_text = Some("Tomorrow at 10:00".into());
            proto.hydrated_footer_text = Some("Clinic".into());
            proto.hydrated_buttons = vec![{
                let mut proto = wa::HydratedTemplateButton::default();
                proto.hydrated_button = Some(HydratedButton::UrlButton(Box::new({
                    let mut proto = HydratedURLButton::default();
                    proto.display_text = Some("Manage booking".into());
                    proto.url = Some("https://example.com/private-token".into());
                    proto
                })));
                proto
            }];
            proto
        };
        for hydrated in [false, true] {
            let message = {
                let mut proto = wa::Message::default();
                proto.template_message = MessageField::some({
                    let mut proto = wa::message::TemplateMessage::default();
                    proto.hydrated_template = if hydrated {
                        MessageField::some(template.clone())
                    } else {
                        MessageField::none()
                    };
                    proto.format =
                        Some(Format::HydratedFourRowTemplate(Box::new(template.clone())));
                    proto
                });
                proto
            };
            assert_eq!(
                readable(&message),
                "Appointment\n\nTomorrow at 10:00\n\nClinic\n\n• Manage booking"
            );
        }
    }

    #[test]
    fn native_flow_and_carousel_text_survive_wrappers() {
        use wa::message::interactive_message::{
            Body, CarouselMessage, InteractiveMessage as Payload, NativeFlowMessage,
            native_flow_message::NativeFlowButton,
        };
        let card = {
            let mut proto = wa::message::InteractiveMessage::default();
            proto.body = MessageField::some({
                let mut proto = Body::default();
                proto.text = Some("Choose an item 🛍️".into());
                proto
            });
            proto.interactive_message = Some(Payload::NativeFlowMessage(Box::new({
                let mut proto = NativeFlowMessage::default();
                proto.buttons = vec![{
                    let mut proto = NativeFlowButton::default();
                    proto.name = Some("quick_reply".into());
                    proto.button_params_json =
                        Some(r#"{"display_text":"Select","id":"hidden","token":"secret"}"#.into());
                    proto
                }];
                proto
            })));
            proto
        };
        let message = {
            let mut proto = wa::Message::default();
            proto.view_once_message = MessageField::some({
                let mut proto = wa::message::FutureProofMessage::default();
                proto.message = MessageField::some({
                    let mut proto = wa::Message::default();
                    proto.interactive_message = MessageField::some({
                        let mut proto = wa::message::InteractiveMessage::default();
                        proto.body = MessageField::some({
                            let mut proto = Body::default();
                            proto.text = Some("Catalog".into());
                            proto
                        });
                        proto.interactive_message = Some(Payload::CarouselMessage(Box::new({
                            let mut proto = CarouselMessage::default();
                            proto.cards = vec![card];
                            proto
                        })));
                        proto
                    });
                    proto
                });
                proto
            });
            proto
        };
        assert_eq!(
            readable(&message),
            "Catalog\n\nChoose an item 🛍️\n\n• Select"
        );
    }

    #[test]
    fn interactive_replies_show_only_the_selected_display_text() {
        use wa::message::buttons_response_message::Response;
        let messages = [
            {
                let mut proto = wa::Message::default();
                proto.buttons_response_message = MessageField::some({
                    let mut proto = wa::message::ButtonsResponseMessage::default();
                    proto.response = Some(Response::SelectedDisplayText("Morning".into()));
                    proto.selected_button_id = Some("hidden".into());
                    proto
                });
                proto
            },
            {
                let mut proto = wa::Message::default();
                proto.list_response_message = MessageField::some({
                    let mut proto = wa::message::ListResponseMessage::default();
                    proto.title = Some("Morning".into());
                    proto
                });
                proto
            },
            {
                let mut proto = wa::Message::default();
                proto.template_button_reply_message = MessageField::some({
                    let mut proto = wa::message::TemplateButtonReplyMessage::default();
                    proto.selected_display_text = Some("Morning".into());
                    proto.selected_id = Some("hidden".into());
                    proto
                });
                proto
            },
            {
                let mut proto = wa::Message::default();
                proto.interactive_response_message = MessageField::some({
                    let mut proto = wa::message::InteractiveResponseMessage::default();
                    proto.body = MessageField::some({
                        let mut proto = wa::message::interactive_response_message::Body::default();
                        proto.text = Some("Morning".into());
                        proto
                    });
                    proto
                });
                proto
            },
        ];
        for message in messages {
            assert_eq!(readable(&message), "Morning");
        }
    }

    #[test]
    fn a_finished_card_download_is_filed_under_that_card_only() {
        let (mut worker, events, _commands, _wa) = worker();
        worker.archive.ensure_chat(PEER, "Demo").unwrap();
        let card = || InteractiveCard {
            image: Some(super::super::media(
                Some(&"image/jpeg".to_owned()),
                Some(1),
                None,
                None,
            )),
            ..Default::default()
        };
        let mut carousel = own_message("carousel", 1);
        carousel.content = Content::Interactive {
            text: String::new(),
            card: Some(Box::new(InteractiveCard {
                carousel: vec![card(), card()],
                ..Default::default()
            })),
        };
        worker.archive.insert_message(&carousel, None).unwrap();
        let key = (PEER.to_owned(), "carousel".to_owned(), Some(1));
        worker.downloads.insert(key.clone());
        let path = std::path::PathBuf::from("/cache/cosmiczap/media/carousel-card-1.jpg");
        worker.downloaded(PEER.into(), "carousel".into(), Some(1), Ok(path.clone()));
        assert!(!worker.downloads.contains(&key));
        assert_eq!(
            worker.archive.carousel_media_paths().unwrap(),
            [(PEER.to_owned(), "carousel".to_owned(), 1, path)]
        );
        assert!(events.try_iter().any(|event| matches!(
            event,
            crate::backend::Event::Media {
                card: Some(1),
                result: Ok(_),
                ..
            }
        )));
    }

    #[test]
    fn nested_images_keep_the_library_download_metadata_and_archive_paths() {
        use wa::message::{
            buttons_message::Header,
            interactive_message::{Header as InteractiveHeader, header::Media},
            template_message::{HydratedFourRowTemplate, hydrated_four_row_template::Title},
        };
        let picture = {
            let mut proto = wa::message::ImageMessage::default();
            proto.mimetype = Some("image/jpeg".into());
            proto.width = Some(640);
            proto.height = Some(480);
            proto.file_length = Some(1234);
            proto.media_key = Some(vec![7; 32]);
            proto.direct_path = Some("/synthetic/image".into());
            proto.jpeg_thumbnail = Some(vec![1, 2, 3]);
            proto
        };
        let messages = [
            {
                let mut proto = wa::Message::default();
                proto.buttons_message = MessageField::some({
                    let mut proto = wa::message::ButtonsMessage::default();
                    proto.header = Some(Header::ImageMessage(Box::new(picture.clone())));
                    proto.content_text = Some("Picture".into());
                    proto
                });
                proto
            },
            {
                let mut proto = wa::Message::default();
                proto.interactive_message = MessageField::some({
                    let mut proto = wa::message::InteractiveMessage::default();
                    proto.header = MessageField::some({
                        let mut proto = InteractiveHeader::default();
                        proto.media = Some(Media::ImageMessage(Box::new(picture.clone())));
                        proto
                    });
                    proto
                });
                proto
            },
            {
                let mut proto = wa::Message::default();
                proto.template_message = MessageField::some({
                    let mut proto = wa::message::TemplateMessage::default();
                    proto.hydrated_template = MessageField::some({
                        let mut proto = HydratedFourRowTemplate::default();
                        proto.title = Some(Title::ImageMessage(Box::new(picture.clone())));
                        proto
                    });
                    proto
                });
                proto
            },
        ];
        for base in messages {
            assert_eq!(image(&base), Some(&picture));
            assert_eq!(super::super::thumbnail_of(&base), picture.jpeg_thumbnail);
            let content = classify(&base).unwrap();
            assert_eq!(content.media().unwrap().width, Some(640));
            let (worker, _events, _commands, _wa) = worker();
            worker.archive.ensure_chat(PEER, "Demo").unwrap();
            let mut message = own_message("image", 123);
            message.content = content;
            let raw = base.encode_to_vec();
            worker.archive.insert_message(&message, Some(&raw)).unwrap();
            let path = std::path::Path::new("/tmp/synthetic-interactive.jpg");
            worker.archive.set_media_path(PEER, "image", path).unwrap();
            let paths = worker.archive.media_paths().unwrap();
            assert_eq!(
                paths,
                vec![(PEER.into(), "image".into(), path.to_path_buf())]
            );
            assert_eq!(worker.archive.raw(PEER, "image").unwrap(), Some(raw));
            worker.archive.clear_media_path(PEER, "image").unwrap();
            assert!(worker.archive.media_paths().unwrap().is_empty());
        }
    }

    #[test]
    fn previous_text_only_interactive_rows_upgrade_to_cards() {
        let (mut worker, _events, _commands, _wa) = worker();
        worker.archive.ensure_chat(PEER, "Demo").unwrap();
        let mut old = own_message("old-interactive", 123);
        old.content =
            serde_json::from_str(r#"{"kind":"interactive","text":"Order ready"}"#).unwrap();
        worker
            .archive
            .insert_message(&old, Some(&buttons().encode_to_vec()))
            .unwrap();
        worker.archive.set_meta("interactive_text", "1").unwrap();
        worker.backfill_interactive();
        assert!(matches!(
            worker
                .archive
                .message(PEER, &old.id)
                .unwrap()
                .unwrap()
                .content,
            Content::Interactive { card: Some(_), .. }
        ));
    }

    #[test]
    fn generic_backfill_keeps_edited_interactive_bodies() {
        let (mut worker, _events, _commands, _wa) = worker();
        worker.archive.ensure_chat(PEER, "Demo").unwrap();
        let mut edited = own_message("edited-interactive", 1);
        edited.content = Content::text("edited text");
        edited.edited = true;
        worker
            .archive
            .insert_message(&edited, Some(&buttons().encode_to_vec()))
            .unwrap();
        // An archive that never reached the current derived version.
        worker.backfill();
        worker.backfill_interactive();
        assert_eq!(
            worker
                .archive
                .message(PEER, "edited-interactive")
                .unwrap()
                .unwrap()
                .content,
            Content::text("edited text")
        );
    }

    #[test]
    fn backfill_recovers_search_and_preview_preserving_local_message_state() {
        let (mut worker, _events, _commands, _wa) = worker();
        worker.archive.ensure_chat(PEER, "Demo").unwrap();
        let raw = buttons().encode_to_vec();
        let mut placeholder = own_message("interactive", 123);
        placeholder.content = Content::Unsupported {
            what: "interactive message".into(),
        };
        placeholder.read_at = Some(456);
        placeholder.thumbnail = Some(vec![1, 2]);
        worker
            .archive
            .insert_message(&placeholder, Some(&raw))
            .unwrap();
        worker
            .archive
            .set_reaction(PEER, &placeholder.id, PEER, false, "👍")
            .unwrap();
        for (id, content) in [
            ("revoked", Content::Revoked),
            ("edited", Content::text("edited text")),
            (
                "other",
                Content::Unsupported {
                    what: "product".into(),
                },
            ),
        ] {
            let mut message = own_message(id, 1);
            message.content = content;
            worker.archive.insert_message(&message, Some(&raw)).unwrap();
        }
        let mut missing = own_message("no-raw", 1);
        missing.content = placeholder.content.clone();
        worker.archive.insert_message(&missing, None).unwrap();
        let mut edited_placeholder = placeholder.clone();
        edited_placeholder.id = "edited-placeholder".into();
        edited_placeholder.edited = true;
        edited_placeholder.timestamp = 1;
        worker
            .archive
            .insert_message(&edited_placeholder, Some(&raw))
            .unwrap();
        worker.archive.set_meta("derived", "4").unwrap();
        worker.backfill();
        worker.backfill_interactive();
        let recovered = worker
            .archive
            .message(PEER, "interactive")
            .unwrap()
            .unwrap();
        assert_eq!(recovered.content, classify(&buttons()).unwrap());
        assert_eq!(recovered.read_at, placeholder.read_at);
        assert_eq!(recovered.thumbnail, placeholder.thumbnail);
        assert_eq!(recovered.reactions[0].emoji, "👍");
        assert_eq!(worker.archive.raw(PEER, "interactive").unwrap(), Some(raw));
        assert_eq!(
            worker
                .archive
                .message(PEER, "revoked")
                .unwrap()
                .unwrap()
                .content,
            Content::Revoked
        );
        assert_eq!(
            worker
                .archive
                .message(PEER, "edited")
                .unwrap()
                .unwrap()
                .content,
            Content::text("edited text")
        );
        assert_eq!(
            worker
                .archive
                .message(PEER, "no-raw")
                .unwrap()
                .unwrap()
                .content,
            missing.content
        );
        assert_eq!(
            worker
                .archive
                .message(PEER, "edited-placeholder")
                .unwrap()
                .unwrap()
                .content,
            placeholder.content
        );
        assert!(matches!(
            worker
                .archive
                .message(PEER, "other")
                .unwrap()
                .unwrap()
                .content,
            Content::Unsupported { .. }
        ));
        assert_eq!(
            worker.archive.search_messages("Collect", 10).unwrap().len(),
            1
        );
        assert_eq!(
            worker.archive.chats().unwrap()[0]
                .last
                .as_ref()
                .unwrap()
                .summary,
            "Order ready 📦"
        );
        // A second startup must leave even a subsequently edited body intact.
        worker
            .archive
            .set_derived(
                PEER,
                "interactive",
                &Content::text("changed"),
                &[],
                None,
                false,
            )
            .unwrap();
        worker.backfill_interactive();
        assert_eq!(
            worker
                .archive
                .message(PEER, "interactive")
                .unwrap()
                .unwrap()
                .content,
            Content::text("changed")
        );
    }
    #[test]
    fn carousel_cards_keep_their_own_actions_images_and_cached_paths() {
        use wa::message::interactive_message::{
            Body, CarouselMessage, Header, InteractiveMessage as Payload, NativeFlowMessage,
            header::Media as HeaderMedia, native_flow_message::NativeFlowButton,
        };
        let cards = (0..2)
            .map(|index| {
                let mut proto = wa::message::InteractiveMessage::default();
                proto.body = MessageField::some({
                    let mut proto = Body::default();
                    proto.text = Some(format!("Card {index}"));
                    proto
                });
                proto.header = MessageField::some({
                    let mut proto = Header::default();
                    proto.media = Some(HeaderMedia::ImageMessage(Box::new({
                        let mut proto = wa::message::ImageMessage::default();
                        proto.direct_path = Some(format!("/image-{index}"));
                        proto.media_key = Some(vec![index as u8; 32]);
                        proto.jpeg_thumbnail = Some(vec![index as u8]);
                        proto
                    })));
                    proto
                });
                proto.interactive_message = Some(Payload::NativeFlowMessage(Box::new({
                    let mut proto = NativeFlowMessage::default();
                    proto.buttons = vec![
                        {
                            let mut proto = NativeFlowButton::default();
                            proto.name = Some("cta_copy".into());
                            proto.button_params_json = Some(format!(
                                r#"{{"display_text":"Copy","copy_code":"CODE{index}"}}"#
                            ));
                            proto
                        },
                        {
                            let mut proto = NativeFlowButton::default();
                            proto.name = Some("cta_url".into());
                            proto.button_params_json = Some(format!(
                                r#"{{"display_text":"Open","url":"https://example.com/{index}"}}"#
                            ));
                            proto
                        },
                        {
                            let mut proto = NativeFlowButton::default();
                            proto.name = Some("quick_reply".into());
                            proto.button_params_json =
                                Some(r#"{"display_text":"Reply","id":"hidden"}"#.into());
                            proto
                        },
                    ];
                    proto
                })));
                proto
            })
            .collect();
        let raw = {
            let mut proto = wa::Message::default();
            proto.interactive_message = MessageField::some({
                let mut proto = wa::message::InteractiveMessage::default();
                proto.body = MessageField::some({
                    let mut proto = Body::default();
                    proto.text = Some("Collection".into());
                    proto
                });
                proto.interactive_message = Some(Payload::CarouselMessage(Box::new({
                    let mut proto = CarouselMessage::default();
                    proto.cards = cards;
                    proto
                })));
                proto
            });
            proto
        };
        let content = classify(&raw).unwrap();
        let Content::Interactive {
            card: Some(card), ..
        } = &content
        else {
            panic!("card")
        };
        assert_eq!(card.body, "Collection");
        assert!(!card.needs_phone);
        assert_eq!(card.carousel.len(), 2);
        assert!(image_at(&raw, Some(2)).is_none());
        for (index, child) in card.carousel.iter().enumerate() {
            assert_eq!(child.body, format!("Card {index}"));
            assert_eq!(
                child.buttons[0].action,
                InteractiveAction::Copy(format!("CODE{index}"))
            );
            assert_eq!(
                child.buttons[1].url,
                Some(format!("https://example.com/{index}"))
            );
            assert_eq!(child.buttons[2].action, InteractiveAction::Unavailable);
            assert_eq!(
                image_at(&raw, Some(index)).unwrap().direct_path,
                Some(format!("/image-{index}"))
            );
            assert_eq!(child.thumbnail, Some(vec![index as u8]));
        }
        let (mut worker, _, _, _) = worker();
        worker.archive.ensure_chat(PEER, "Demo").unwrap();
        let mut row = own_message("carousel", 123);
        row.content = content;
        worker
            .archive
            .insert_message(&row, Some(&raw.encode_to_vec()))
            .unwrap();
        for index in 0..2 {
            worker
                .archive
                .put_media_path_at(
                    PEER,
                    &row.id,
                    Some(index),
                    Some(std::path::Path::new(&format!("/tmp/card-{index}.jpg"))),
                )
                .unwrap();
        }
        assert_eq!(worker.archive.carousel_media_paths().unwrap().len(), 2);
        worker.archive.set_meta("interactive_text", "3").unwrap();
        worker.backfill_interactive();
        let mut row = worker.archive.message(PEER, &row.id).unwrap().unwrap();
        assert_eq!(
            row.content.media_at_mut(Some(1)).unwrap().path.as_deref(),
            Some(std::path::Path::new("/tmp/card-1.jpg"))
        );
        assert!(
            worker
                .archive
                .put_media_path_at(PEER, &row.id, Some(9), None)
                .unwrap()
                .is_none()
        );
        worker
            .archive
            .put_media_path_at(PEER, &row.id, Some(0), None)
            .unwrap();
        let paths = worker.archive.carousel_media_paths().unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].2, 1);
    }

    #[test]
    fn list_choices_belong_to_the_menu_not_the_message_body() {
        let raw = {
            let mut proto = wa::Message::default();
            proto.list_message = MessageField::some({
                let mut proto = wa::message::ListMessage::default();
                proto.title = Some("Workshop sessions".into());
                proto.description = Some("Choose a session".into());
                proto.button_text = Some("Browse".into());
                proto.list_type = Some(wa::message::list_message::ListType::SINGLE_SELECT);
                proto.sections = vec![{
                    let mut proto = wa::message::list_message::Section::default();
                    proto.title = Some("Morning".into());
                    proto.rows = vec![{
                        let mut proto = wa::message::list_message::Row::default();
                        proto.title = Some("Drawing".into());
                        proto.description = Some("Materials included".into());
                        proto.row_id = Some("private".into());
                        proto
                    }];
                    proto
                }];
                proto
            });
            proto
        };
        let Content::Interactive {
            text,
            card: Some(card),
        } = classify(&raw).unwrap()
        else {
            panic!("card")
        };
        assert_eq!(card.body, "Workshop sessions\n\nChoose a session");
        assert!(text.contains("Drawing"));
        assert!(!text.contains("private"));
        assert!(
            matches!(&card.buttons[0].action, InteractiveAction::Select(options) if options[0].description == "Materials included")
        );
    }
}
