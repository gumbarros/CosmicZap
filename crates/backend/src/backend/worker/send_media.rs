//! Sends files, pasted pictures, and voice messages.

use super::*;

impl Worker {
    pub(super) fn send_turn(&mut self, chat: &ChatId) -> (Option<oneshot::Receiver<()>>, SendTurn) {
        take_turn(&mut self.send_turns, self.privacy.generation, chat)
    }

    /// Dispatches selected files with the first attachment carrying the caption and quote.
    pub(super) fn send_files(
        &mut self,
        chat: ChatId,
        paths: Vec<PathBuf>,
        options: FileSendOptions,
        caption: Option<String>,
        mentions: Vec<String>,
        quoting: Option<crate::model::ReplyTarget>,
    ) {
        let FileSendOptions {
            documents,
            view_once,
        } = options;
        let unsent = |paths, caption| Unsent::Files {
            paths,
            documents,
            view_once,
            caption,
        };
        if view_once
            && (documents
                || paths.len() != 1
                || !paths
                    .first()
                    .is_some_and(|path| super::super::is_view_once_photo_file(path)))
        {
            self.refuse(
                chat,
                quoting,
                unsent(paths, caption),
                Refusal::UnsupportedViewOnce,
            );
            return;
        }
        let mut quote = match self.quote_target(&chat, quoting.as_ref()) {
            Ok(quote) => quote,
            Err(reason) => {
                self.refuse(chat, quoting, unsent(paths, caption), reason);
                return;
            }
        };
        let Some(client) = self.connected_client() else {
            self.refuse(chat, quoting, unsent(paths, caption), Refusal::Offline);
            return;
        };
        let mut mentions = mentions;
        if caption
            .as_deref()
            .is_some_and(|text| self.wants_mention_all(&chat, text))
        {
            crate::mentions::push_everyone_id(&mut mentions);
        }
        for (index, path) in paths.into_iter().enumerate() {
            let client = client.clone();
            // Like the caption, the reply belongs to the first file.
            let quote = quote.take();
            let commands = self.commands.clone();
            let chat = chat.clone();
            let dir = self.dirs.media_cache_dir();
            let me = self.me();
            // Attach the caption to the first file.
            let caption = if index == 0 { caption.clone() } else { None };
            let mentions = if index == 0 {
                mentions.clone()
            } else {
                Vec::new()
            };
            let (previous, turn) = self.send_turn(&chat);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let uploading = Uploading::new(
                self.events.clone(),
                self.waker.clone(),
                turn.gate.clone(),
                chat.clone(),
                name,
            );
            let locale = self.locale;

            tokio::spawn(async move {
                let outcome = async {
                    let bytes = tokio::fs::read(&path)
                        .await
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    let mime = mime_guess2::from_path(&path)
                        .first_or_octet_stream()
                        .to_string();
                    let file_name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned());
                    let mut prepared = if documents {
                        prepare_document(
                            &client,
                            bytes,
                            &mime,
                            file_name.as_deref(),
                            Some(&uploading),
                        )
                        .await?
                    } else {
                        prepare_media(
                            &client,
                            bytes,
                            &mime,
                            file_name.as_deref(),
                            false,
                            Some(&uploading),
                        )
                        .await?
                    };
                    if view_once {
                        mark_view_once_photo(&mut prepared)?;
                    }
                    if uploading.cancelled() {
                        return Err(UPLOAD_CANCELLED.to_owned());
                    }
                    quoted_outbound(
                        &client, &chat, &me, &dir, prepared, caption, mentions, quote,
                    )
                    .await
                }
                .await;
                // Files go out in the order they were picked, whichever was
                // ready first.
                if let Some(previous) = previous {
                    let _ = previous.await;
                }
                match outcome {
                    Ok((mut row, raw)) => {
                        // Stamped now, after the one before it, so it sorts after it.
                        row.timestamp = crate::util::now();
                        let _ = commands.send(Command::Outbound {
                            chat,
                            row: Box::new(row),
                            raw,
                            turn: Some(turn),
                        });
                    }
                    // Cancelled on purpose: nothing to tell.
                    Err(_) if uploading.cancelled() => {}
                    Err(error) => {
                        let _ = commands.send(Command::Sent {
                            chat,
                            id: String::new(),
                            error: Some(
                                crate::i18n::gettext(locale, "Could not send the file: {error}")
                                    .replace("{error}", &failure_text(locale, &error.to_string())),
                            ),
                        });
                    }
                }
            });
        }
    }

    /// Encodes and dispatches pasted image pixels while preserving the quote for a refused send.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn send_pasted_image(
        &mut self,
        chat: ChatId,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        view_once: bool,
        caption: Option<String>,
        mentions: Vec<String>,
        quoting: Option<crate::model::ReplyTarget>,
    ) {
        let unsent = |rgba, caption| Unsent::Image {
            width,
            height,
            rgba,
            view_once,
            caption,
        };
        let quote = match self.quote_target(&chat, quoting.as_ref()) {
            Ok(quote) => quote,
            Err(reason) => {
                self.refuse(chat, quoting, unsent(rgba, caption), reason);
                return;
            }
        };
        let Some(client) = self.connected_client() else {
            self.refuse(chat, quoting, unsent(rgba, caption), Refusal::Offline);
            return;
        };
        let mut mentions = mentions;
        if caption
            .as_deref()
            .is_some_and(|text| self.wants_mention_all(&chat, text))
        {
            crate::mentions::push_everyone_id(&mut mentions);
        }
        let (previous, turn) = self.send_turn(&chat);
        let commands = self.commands.clone();
        let dir = self.dirs.media_cache_dir();
        let me = self.me();
        // A pasted picture has no name; the strip calls it a picture.
        let uploading = Uploading::new(
            self.events.clone(),
            self.waker.clone(),
            turn.gate.clone(),
            chat.clone(),
            String::new(),
        );
        let locale = self.locale;

        tokio::spawn(async move {
            let outcome = async {
                let photo = tokio::task::spawn_blocking(move || {
                    let image = image::RgbaImage::from_raw(width, height, rgba)
                        .ok_or_else(|| "Clipboard image data is invalid".to_owned())?;
                    InlinePhoto::from_pixels(&image::DynamicImage::ImageRgba8(image))
                })
                .await
                .map_err(|error| error.to_string())??;
                let mut prepared = prepare_photo(&client, photo, Some(&uploading)).await?;
                if view_once {
                    mark_view_once_photo(&mut prepared)?;
                }
                if uploading.cancelled() {
                    return Err(UPLOAD_CANCELLED.to_owned());
                }
                quoted_outbound(
                    &client, &chat, &me, &dir, prepared, caption, mentions, quote,
                )
                .await
            }
            .await;
            // Pictures go out in the order they were staged.
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            match outcome {
                Ok((mut row, raw)) => {
                    // Stamped now, after the one before it, so it sorts after it.
                    row.timestamp = crate::util::now();
                    let _ = commands.send(Command::Outbound {
                        chat,
                        row: Box::new(row),
                        raw,
                        turn: Some(turn),
                    });
                }
                Err(_) if uploading.cancelled() => {}
                Err(error) => {
                    let _ = commands.send(Command::Sent {
                        chat,
                        id: String::new(),
                        error: Some(
                            crate::i18n::gettext(locale, "Could not send the picture: {error}")
                                .replace("{error}", &failure_text(locale, &error.to_string())),
                        ),
                    });
                }
            }
        });
    }

    /// Encodes and sends an OGG/Opus voice message with optional quote.
    pub(super) fn send_voice(
        &mut self,
        chat: ChatId,
        samples: Vec<f32>,
        quoting: Option<crate::model::ReplyTarget>,
    ) {
        let (context, shown) = match self.quote_target(&chat, quoting.as_ref()) {
            Ok(Some((context, shown))) => (Some(Box::new(context)), Some(shown)),
            Ok(None) => (None, None),
            Err(reason) => {
                self.refuse(chat, quoting, Unsent::Voice(samples), reason);
                return;
            }
        };
        let Some(client) = self.connected_client() else {
            self.refuse(chat, quoting, Unsent::Voice(samples), Refusal::Offline);
            return;
        };
        let commands = self.commands.clone();
        let dir = self.dirs.media_cache_dir();
        let me = self.me();
        let locale = self.locale;

        tokio::spawn(async move {
            let outcome = async {
                let (bytes, seconds, waveform) = tokio::task::spawn_blocking(move || {
                    let mut samples = samples;
                    crate::voice::normalize(&mut samples);
                    let seconds = (samples.len() as f64 / f64::from(crate::voice::RATE))
                        .round()
                        .max(1.0) as u32;
                    let waveform = crate::voice::waveform(&samples);
                    crate::voice::encode(&samples).map(|bytes| (bytes, seconds, waveform))
                })
                .await
                .map_err(|error| error.to_string())??;
                let prepared = prepare_voice(&client, bytes, seconds, waveform, context).await?;
                file_outbound(&client, &chat, &me, &dir, prepared, None, Vec::new()).await
            }
            .await;
            match outcome {
                Ok((mut row, raw)) => {
                    row.quoted = shown;
                    let _ = commands.send(Command::Outbound {
                        chat,
                        row: Box::new(row),
                        raw,
                        turn: None,
                    });
                }
                Err(error) => {
                    let _ = commands.send(Command::Sent {
                        chat,
                        id: String::new(),
                        error: Some(
                            crate::i18n::gettext(
                                locale,
                                "Could not send the voice message: {error}",
                            )
                            .replace("{error}", &failure_text(locale, &error.to_string())),
                        ),
                    });
                }
            }
        });
    }
}
